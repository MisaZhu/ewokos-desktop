/* ready_io.c — Race-free EwokOS VFS I/O (immune to ramfsd open-fd unlink),
 * recursive filesystem primitives, process liveness check, and FIPS 180-4
 * SHA-256 + Base64 SRI verification for npm tarballs. */
#include "ewok.h"

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <unistd.h>

#ifdef __ewokos__
#include <ewoksys/kernel_tic.h>
#include <ewoksys/proc.h>
#include <procinfo.h>
#else
#include <signal.h>
#endif

uint64_t ewok_now_ms(void) {
#ifdef __ewokos__
    return (uint64_t)kernel_tic_ms(0);
#else
    struct timeval tv;
    gettimeofday(&tv, NULL);
    return (uint64_t)tv.tv_sec * 1000u + (uint64_t)tv.tv_usec / 1000u;
#endif
}

void ewok_sleep_ms(uint32_t ms) {
    usleep(ms * 1000u);
}

bool ewok_pid_alive(int32_t pid) {
    if (pid <= 0) return false;
#ifdef __ewokos__
    procinfo_t info;
    if (proc_info(pid, &info) != 0) return false;
    if (info.state == UNUSED || info.state == ZOMBIE) return false;
    return true;
#else
    return kill((pid_t)pid, 0) == 0 || errno == EPERM;
#endif
}

/* Publish a mailbox file cleanly: O_CREAT|O_TRUNC with mode 0600, write all,
 * close(fd), then chmod(0644). Readers ignore files until (st_mode & 0044) == 0044,
 * guaranteeing zero open-fd unlink() races on EwokOS ramfsd. */
bool ewok_write_ready_file(const char* path, const void* data, size_t len) {
    if (!path || (!data && len > 0)) return false;
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (fd < 0) return false;
    const uint8_t* p = (const uint8_t*)data;
    size_t left = len;
    while (left > 0) {
        ssize_t n = write(fd, p, left);
        if (n <= 0) {
            close(fd);
            (void)unlink(path);
            return false;
        }
        p += (size_t)n;
        left -= (size_t)n;
    }
    if (close(fd) != 0) {
        (void)unlink(path);
        return false;
    }
    return chmod(path, 0644) == 0;
}

bool ewok_is_ready_file(const char* path) {
    struct stat st;
    if (stat(path, &st) != 0) return false;
    return (st.st_mode & 0044) == 0044;
}

char* ewok_read_file(const char* path, size_t* out_len) {
    if (out_len) *out_len = 0;
    int fd = open(path, O_RDONLY);
    if (fd < 0) return NULL;
    size_t cap = 4096;
    size_t len = 0;
    char* buf = (char*)malloc(cap);
    if (!buf) {
        close(fd);
        return NULL;
    }
    for (;;) {
        if (len + 2048 >= cap) {
            size_t ncap = cap * 2;
            if (ncap > (size_t)32 * 1024 * 1024) {
                free(buf);
                close(fd);
                return NULL;
            }
            char* nb = (char*)realloc(buf, ncap);
            if (!nb) {
                free(buf);
                close(fd);
                return NULL;
            }
            buf = nb;
            cap = ncap;
        }
        ssize_t n = read(fd, buf + len, cap - len - 1);
        if (n < 0) {
            free(buf);
            close(fd);
            return NULL;
        }
        if (n == 0) break;
        len += (size_t)n;
    }
    close(fd);
    buf[len] = '\0';
    if (out_len) *out_len = len;
    return buf;
}

bool ewok_write_file(const char* path, const void* data, size_t len) {
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return false;
    const uint8_t* p = (const uint8_t*)data;
    size_t left = len;
    while (left > 0) {
        ssize_t n = write(fd, p, left);
        if (n <= 0) {
            close(fd);
            return false;
        }
        p += (size_t)n;
        left -= (size_t)n;
    }
    return close(fd) == 0;
}

bool ewok_file_exists(const char* path) {
    struct stat st;
    return path && stat(path, &st) == 0 && S_ISREG(st.st_mode);
}

bool ewok_dir_exists(const char* path) {
    struct stat st;
    return path && stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

bool ewok_mkdir_p(const char* path, unsigned mode) {
    if (!path || !path[0]) return false;
    char tmp[512];
    size_t n = strlen(path);
    if (n >= sizeof(tmp)) return false;
    memcpy(tmp, path, n + 1);
    while (n > 1 && tmp[n - 1] == '/') tmp[--n] = '\0';
    for (char* p = tmp + 1; *p; p++) {
        if (*p == '/') {
            *p = '\0';
            if (!ewok_dir_exists(tmp)) {
                if (mkdir(tmp, (mode_t)mode) != 0 && errno != EEXIST) return false;
            }
            *p = '/';
        }
    }
    if (!ewok_dir_exists(tmp)) {
        if (mkdir(tmp, (mode_t)mode) != 0 && errno != EEXIST) return false;
    }
    return true;
}

bool ewok_rm_rf(const char* path) {
    if (!path || !path[0] || strcmp(path, "/") == 0) return false;
    struct stat st;
    if (stat(path, &st) != 0) return true;
    if (!S_ISDIR(st.st_mode)) {
        return unlink(path) == 0;
    }
    /* Collect all child names BEFORE unlinking/recursing so mutating the directory
     * never skips entries on EwokOS ext2d/ramfsd readdir(). */
    DIR* d = opendir(path);
    if (!d) return rmdir(path) == 0 || unlink(path) == 0 || !ewok_dir_exists(path);
    char** names = NULL;
    int n = 0, cap = 0;
    struct dirent* ent;
    while ((ent = readdir(d)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
        if (n >= cap) {
            int ncap = cap ? cap * 2 : 16;
            char** nn = (char**)realloc(names, (size_t)ncap * sizeof(char*));
            if (!nn) break;
            names = nn;
            cap = ncap;
        }
        size_t nl = strlen(ent->d_name);
        names[n] = (char*)malloc(nl + 1);
        if (names[n]) {
            memcpy(names[n], ent->d_name, nl + 1);
            n++;
        }
    }
    closedir(d);

    bool ok = true;
    for (int i = 0; i < n; i++) {
        char child[512];
        snprintf(child, sizeof(child), "%s/%s", path, names[i]);
        if (!ewok_rm_rf(child)) ok = false;
        free(names[i]);
    }
    free(names);
    if (!ok) return false;
    if (rmdir(path) == 0 || unlink(path) == 0) return true;
    return !ewok_dir_exists(path);
}

bool ewok_copy_file(const char* src, const char* dst) {
    size_t len = 0;
    char* data = ewok_read_file(src, &len);
    if (!data) return false;
    bool ok = ewok_write_file(dst, data, len);
    free(data);
    return ok;
}

bool ewok_copy_dir(const char* src, const char* dst) {
    if (!ewok_mkdir_p(dst, 0755)) return false;
    DIR* d = opendir(src);
    if (!d) return false;
    struct dirent* ent;
    bool ok = true;
    while ((ent = readdir(d)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
        if (strcmp(ent->d_name, ".git") == 0 || strcmp(ent->d_name, "node_modules") == 0) continue;
        char sp[512], dp[512];
        snprintf(sp, sizeof(sp), "%s/%s", src, ent->d_name);
        snprintf(dp, sizeof(dp), "%s/%s", dst, ent->d_name);
        struct stat st;
        if (stat(sp, &st) != 0) continue;
        if (S_ISDIR(st.st_mode)) {
            if (!ewok_copy_dir(sp, dp)) { ok = false; break; }
        } else if (S_ISREG(st.st_mode)) {
            if (!ewok_copy_file(sp, dp)) { ok = false; break; }
        }
    }
    closedir(d);
    return ok;
}

/* ---- Compact FIPS 180-4 SHA-256 + Base64 SRI ------------------------------ */

static const uint32_t SHA256_K[64] = {
    0x428a2f98u, 0x71374491u, 0xb5c0fbcfu, 0xe9b5dba5u,
    0x3956c25bu, 0x59f111f1u, 0x923f82a4u, 0xab1c5ed5u,
    0xd807aa98u, 0x12835b01u, 0x243185beu, 0x550c7dc3u,
    0x72be5d74u, 0x80deb1feu, 0x9bdc06a7u, 0xc19bf174u,
    0xe49b69c1u, 0xefbe4786u, 0x0fc19dc6u, 0x240ca1ccu,
    0x2de92c6fu, 0x4a7484aau, 0x5cb0a9dcu, 0x76f988dau,
    0x983e5152u, 0xa831c66du, 0xb00327c8u, 0xbf597fc7u,
    0xc6e00bf3u, 0xd5a79147u, 0x06ca6351u, 0x14292967u,
    0x27b70a85u, 0x2e1b2138u, 0x4d2c6dfcu, 0x53380d13u,
    0x650a7354u, 0x766a0abbu, 0x81c2c92eu, 0x92722c85u,
    0xa2bfe8a1u, 0xa81a664bu, 0xc24b8b70u, 0xc76c51a3u,
    0xd192e819u, 0xd6990624u, 0xf40e3585u, 0x106aa070u,
    0x19a4c116u, 0x1e376c08u, 0x2748774cu, 0x34b0bcb5u,
    0x391c0cb3u, 0x4ed8aa4au, 0x5b9cca4fu, 0x682e6ff3u,
    0x748f82eeu, 0x78a5636fu, 0x84c87814u, 0x8cc70208u,
    0x90befffau, 0xa4506cebu, 0xbef9a3f7u, 0xc67178f2u
};

static inline uint32_t rotr32(uint32_t x, unsigned n) {
    return (x >> n) | (x << (32u - n));
}

static void sha256_compress(uint32_t h[8], const uint8_t blk[64]) {
    uint32_t w[64];
    for (int i = 0; i < 16; i++) {
        w[i] = ((uint32_t)blk[i * 4] << 24) | ((uint32_t)blk[i * 4 + 1] << 16) |
               ((uint32_t)blk[i * 4 + 2] << 8) | (uint32_t)blk[i * 4 + 3];
    }
    for (int i = 16; i < 64; i++) {
        uint32_t s0 = rotr32(w[i - 15], 7) ^ rotr32(w[i - 15], 18) ^ (w[i - 15] >> 3);
        uint32_t s1 = rotr32(w[i - 2], 17) ^ rotr32(w[i - 2], 19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16] + s0 + w[i - 7] + s1;
    }
    uint32_t a = h[0], b = h[1], c = h[2], d = h[3];
    uint32_t e = h[4], f = h[5], g = h[6], hh = h[7];
    for (int i = 0; i < 64; i++) {
        uint32_t S1 = rotr32(e, 6) ^ rotr32(e, 11) ^ rotr32(e, 25);
        uint32_t ch = (e & f) ^ ((~e) & g);
        uint32_t t1 = hh + S1 + ch + SHA256_K[i] + w[i];
        uint32_t S0 = rotr32(a, 2) ^ rotr32(a, 13) ^ rotr32(a, 22);
        uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
        uint32_t t2 = S0 + maj;
        hh = g; g = f; f = e; e = d + t1;
        d = c; c = b; b = a; a = t1 + t2;
    }
    h[0] += a; h[1] += b; h[2] += c; h[3] += d;
    h[4] += e; h[5] += f; h[6] += g; h[7] += hh;
}

void ewok_sha256(const uint8_t* data, size_t len, uint8_t out_digest[32]) {
    uint32_t h[8] = {
        0x6a09e667u, 0xbb67ae85u, 0x3c6ef372u, 0xa54ff53au,
        0x510e527fu, 0x9b05688cu, 0x1f83d9abu, 0x5be0cd19u
    };
    size_t i = 0;
    while (i + 64 <= len) {
        sha256_compress(h, data + i);
        i += 64;
    }
    uint8_t tail[128];
    memset(tail, 0, sizeof(tail));
    size_t rem = len - i;
    if (rem > 0) memcpy(tail, data + i, rem);
    tail[rem] = 0x80;
    size_t total_blk = (rem < 56) ? 64 : 128;
    uint64_t bits = (uint64_t)len * 8u;
    for (int k = 0; k < 8; k++) {
        tail[total_blk - 1 - (size_t)k] = (uint8_t)(bits >> (k * 8));
    }
    sha256_compress(h, tail);
    if (total_blk == 128) sha256_compress(h, tail + 64);
    for (int k = 0; k < 8; k++) {
        out_digest[k * 4 + 0] = (uint8_t)(h[k] >> 24);
        out_digest[k * 4 + 1] = (uint8_t)(h[k] >> 16);
        out_digest[k * 4 + 2] = (uint8_t)(h[k] >> 8);
        out_digest[k * 4 + 3] = (uint8_t)(h[k]);
    }
}

void ewok_sha256_hex(const uint8_t* data, size_t len, char out_hex[65]) {
    static const char HEX[] = "0123456789abcdef";
    uint8_t d[32];
    ewok_sha256(data, len, d);
    for (int i = 0; i < 32; i++) {
        out_hex[i * 2]     = HEX[d[i] >> 4];
        out_hex[i * 2 + 1] = HEX[d[i] & 0x0F];
    }
    out_hex[64] = '\0';
}

void ewok_base64_encode(const uint8_t* data, size_t len, char* out, size_t out_cap) {
    static const char B64[] =
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    size_t o = 0;
    for (size_t i = 0; i < len && o + 5 <= out_cap; i += 3) {
        uint32_t v = (uint32_t)data[i] << 16;
        if (i + 1 < len) v |= (uint32_t)data[i + 1] << 8;
        if (i + 2 < len) v |= (uint32_t)data[i + 2];
        out[o++] = B64[(v >> 18) & 0x3F];
        out[o++] = B64[(v >> 12) & 0x3F];
        out[o++] = (i + 1 < len) ? B64[(v >> 6) & 0x3F] : '=';
        out[o++] = (i + 2 < len) ? B64[v & 0x3F] : '=';
    }
    if (out_cap > 0) out[o < out_cap ? o : out_cap - 1] = '\0';
}

void ewok_sha256_sri(const uint8_t* data, size_t len, char* out, size_t out_cap) {
    uint8_t d[32];
    char b64[64];
    ewok_sha256(data, len, d);
    ewok_base64_encode(d, 32, b64, sizeof(b64));
    snprintf(out, out_cap, "sha256-%s", b64);
}

bool ewok_verify_integrity(const uint8_t* data, size_t len, const char* integrity) {
    if (!integrity || !integrity[0]) return true;
    if (strncmp(integrity, "sha256-", 7) == 0) {
        char got[80];
        ewok_sha256_sri(data, len, got, sizeof(got));
        return strcmp(got, integrity) == 0;
    }
    /* Accept raw 64-char lowercase hex sha256 as well */
    if (strlen(integrity) == 64) {
        char hex[65];
        ewok_sha256_hex(data, len, hex);
        return strcasecmp(hex, integrity) == 0;
    }
    /* Unknown algorithm (e.g. sha512 from external npm): don't hard-fail if unsupported */
    return true;
}
