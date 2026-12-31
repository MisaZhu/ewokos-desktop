/* http_tar.c — Pure-C HTTP/1.1 client over POSIX sockets (Content-Length,
 * chunked transfer, redirects) + streaming zlib gzip + POSIX ustar .tgz
 * extractor with path-traversal hardening and npm `package/` prefix stripping. */
#include "ewok.h"

#include <arpa/inet.h>
#include <ctype.h>
#include <errno.h>
#include <netdb.h>
#include <netinet/in.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>
#ifndef EWOK_NO_ZLIB
#include <zlib.h>
#endif

void ewok_http_resp_free(ewok_http_resp_t* r) {
    if (!r) return;
    free(r->body);
    memset(r, 0, sizeof(*r));
}

void ewok_url_encode_component(const char* s, char* out, size_t out_cap) {
    static const char HEX[] = "0123456789ABCDEF";
    if (!out || out_cap == 0) return;
    size_t o = 0;
    for (; s && *s && o + 4 <= out_cap; s++) {
        unsigned char c = (unsigned char)*s;
        if (isalnum(c) || c == '-' || c == '_' || c == '.' || c == '~') {
            out[o++] = (char)c;
        } else {
            out[o++] = '%';
            out[o++] = HEX[c >> 4];
            out[o++] = HEX[c & 0x0F];
        }
    }
    out[o < out_cap ? o : out_cap - 1] = '\0';
}

typedef struct {
    char     host[128];
    uint16_t port;
    char     path[512];
} parsed_url_t;

static bool parse_http_url(const char* url, parsed_url_t* out, char* err, size_t err_cap) {
    memset(out, 0, sizeof(*out));
    if (!url || strncmp(url, "http://", 7) != 0) {
        snprintf(err, err_cap, "only http:// URLs are supported (got '%s')", url ? url : "");
        return false;
    }
    const char* p = url + 7;
    const char* slash = strchr(p, '/');
    const char* host_end = slash ? slash : p + strlen(p);
    const char* colon = NULL;
    for (const char* q = p; q < host_end; q++) {
        if (*q == ':') { colon = q; break; }
    }
    size_t hlen = colon ? (size_t)(colon - p) : (size_t)(host_end - p);
    if (hlen == 0 || hlen >= sizeof(out->host)) {
        snprintf(err, err_cap, "invalid host in URL '%s'", url);
        return false;
    }
    memcpy(out->host, p, hlen);
    out->host[hlen] = '\0';
    if (colon) {
        long port = strtol(colon + 1, NULL, 10);
        if (port <= 0 || port > 65535) {
            snprintf(err, err_cap, "invalid port in URL '%s'", url);
            return false;
        }
        out->port = (uint16_t)port;
    } else {
        out->port = 80;
    }
    if (slash) {
        size_t plen = strlen(slash);
        if (plen >= sizeof(out->path)) {
            snprintf(err, err_cap, "URL path too long");
            return false;
        }
        memcpy(out->path, slash, plen + 1);
    } else {
        strcpy(out->path, "/");
    }
    return true;
}

static int connect_tcp(const char* host, uint16_t port, int timeout_ms,
                       char* err, size_t err_cap) {
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons(port);

    if (inet_pton(AF_INET, host, &addr.sin_addr) != 1) {
        struct hostent* he = gethostbyname(host);
        if (!he || !he->h_addr_list || !he->h_addr_list[0]) {
            snprintf(err, err_cap, "failed to resolve host '%s'", host);
            return -1;
        }
        memcpy(&addr.sin_addr, he->h_addr_list[0], sizeof(addr.sin_addr));
    }

    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        snprintf(err, err_cap, "socket() failed (errno=%d)", errno);
        return -1;
    }

    if (timeout_ms > 0) {
        struct timeval tv;
        tv.tv_sec = timeout_ms / 1000;
        tv.tv_usec = (timeout_ms % 1000) * 1000;
        (void)setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
        (void)setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
    }

    if (connect(fd, (struct sockaddr*)&addr, sizeof(addr)) != 0) {
        snprintf(err, err_cap, "connect(%s:%u) failed (errno=%d)", host, (unsigned)port, errno);
        close(fd);
        return -1;
    }
    return fd;
}

static bool send_all(int fd, const void* buf, size_t len) {
    const uint8_t* p = (const uint8_t*)buf;
    while (len > 0) {
        ssize_t n = send(fd, p, len, 0);
        if (n <= 0) return false;
        p += (size_t)n;
        len -= (size_t)n;
    }
    return true;
}

static bool decode_chunked(const uint8_t* in, size_t in_len,
                           uint8_t** out_buf, size_t* out_len) {
    uint8_t* res = NULL;
    size_t rlen = 0, rcap = 0;
    size_t pos = 0;
    while (pos < in_len) {
        /* Read chunk size line */
        size_t line_end = pos;
        while (line_end + 1 < in_len && !(in[line_end] == '\r' && in[line_end + 1] == '\n')) {
            line_end++;
        }
        if (line_end + 1 >= in_len) break;
        char num[32];
        size_t nl = line_end - pos;
        if (nl >= sizeof(num)) nl = sizeof(num) - 1;
        memcpy(num, in + pos, nl);
        num[nl] = '\0';
        char* semi = strchr(num, ';');
        if (semi) *semi = '\0';
        unsigned long chunk_sz = strtoul(num, NULL, 16);
        pos = line_end + 2;
        if (chunk_sz == 0) break;
        if (pos + chunk_sz > in_len) {
            chunk_sz = in_len - pos;
        }
        if (rlen + chunk_sz + 1 > rcap) {
            size_t ncap = rcap ? rcap * 2 : 4096;
            while (ncap < rlen + chunk_sz + 1) ncap *= 2;
            uint8_t* nb = (uint8_t*)realloc(res, ncap);
            if (!nb) { free(res); return false; }
            res = nb;
            rcap = ncap;
        }
        memcpy(res + rlen, in + pos, chunk_sz);
        rlen += chunk_sz;
        pos += chunk_sz;
        if (pos + 2 <= in_len && in[pos] == '\r' && in[pos + 1] == '\n') pos += 2;
    }
    if (!res) {
        res = (uint8_t*)calloc(1, 1);
    } else {
        res[rlen] = '\0';
    }
    *out_buf = res;
    *out_len = rlen;
    return res != NULL;
}

static bool http_get_once(const char* url, int timeout_ms, ewok_http_resp_t* out,
                          char* redirect_loc, size_t redirect_cap) {
    memset(out, 0, sizeof(*out));
    if (redirect_loc && redirect_cap > 0) redirect_loc[0] = '\0';

    parsed_url_t u;
    if (!parse_http_url(url, &u, out->error, sizeof(out->error))) return false;

    int fd = connect_tcp(u.host, u.port, timeout_ms > 0 ? timeout_ms : 8000,
                         out->error, sizeof(out->error));
    if (fd < 0) return false;

    char req[1024];
    int rlen = snprintf(req, sizeof(req),
        "GET %s HTTP/1.1\r\n"
        "Host: %s:%u\r\n"
        "User-Agent: ewok-cli/%s\r\n"
        "Accept: application/json, application/octet-stream, */*\r\n"
        "Connection: close\r\n\r\n",
        u.path, u.host, (unsigned)u.port, EWOK_CLI_VERSION);
    if (rlen <= 0 || (size_t)rlen >= sizeof(req) || !send_all(fd, req, (size_t)rlen)) {
        snprintf(out->error, sizeof(out->error), "failed to send HTTP request");
        close(fd);
        return false;
    }

    size_t cap = 8192, len = 0;
    uint8_t* raw = (uint8_t*)malloc(cap);
    if (!raw) {
        snprintf(out->error, sizeof(out->error), "out of memory");
        close(fd);
        return false;
    }

    for (;;) {
        if (len + 4096 >= cap) {
            size_t ncap = cap * 2;
            if (ncap > (size_t)32 * 1024 * 1024) {
                snprintf(out->error, sizeof(out->error), "HTTP response exceeds 32 MB limit");
                free(raw);
                close(fd);
                return false;
            }
            uint8_t* nb = (uint8_t*)realloc(raw, ncap);
            if (!nb) {
                snprintf(out->error, sizeof(out->error), "out of memory");
                free(raw);
                close(fd);
                return false;
            }
            raw = nb;
            cap = ncap;
        }
        ssize_t n = recv(fd, raw + len, cap - len - 1, 0);
        if (n < 0) {
            if (errno == EINTR) continue;
            /* Some TCP stacks return ECONNRESET/EAGAIN on EOF after close */
            if (len > 0) break;
            snprintf(out->error, sizeof(out->error), "HTTP recv() failed (errno=%d)", errno);
            free(raw);
            close(fd);
            return false;
        }
        if (n == 0) break;
        len += (size_t)n;
    }
    close(fd);
    raw[len] = '\0';

    /* Find header/body split \r\n\r\n */
    size_t hdr_end = 0;
    bool found_sep = false;
    for (size_t i = 0; i + 3 < len; i++) {
        if (raw[i] == '\r' && raw[i + 1] == '\n' && raw[i + 2] == '\r' && raw[i + 3] == '\n') {
            hdr_end = i;
            found_sep = true;
            break;
        }
    }
    if (!found_sep) {
        snprintf(out->error, sizeof(out->error), "malformed HTTP response (missing header terminator)");
        free(raw);
        return false;
    }

    /* Parse status line: HTTP/1.x NNN ... */
    char* sp = (char*)memchr(raw, ' ', hdr_end);
    if (!sp) {
        snprintf(out->error, sizeof(out->error), "malformed HTTP status line");
        free(raw);
        return false;
    }
    out->status = (int)strtol(sp + 1, NULL, 10);

    bool is_chunked = false;
    long content_len = -1;
    size_t line_pos = 0;
    while (line_pos < hdr_end) {
        size_t le = line_pos;
        while (le < hdr_end && raw[le] != '\r') le++;
        size_t llen = le - line_pos;
        if (line_pos > 0 && llen > 0) {
            const char* line = (const char*)(raw + line_pos);
            if (llen > 18 && strncasecmp(line, "Transfer-Encoding:", 18) == 0) {
                if (strstr(line + 18, "chunked") != NULL) is_chunked = true;
            } else if (llen > 15 && strncasecmp(line, "Content-Length:", 15) == 0) {
                content_len = strtol(line + 15, NULL, 10);
            } else if (llen > 13 && strncasecmp(line, "Content-Type:", 13) == 0) {
                const char* v = line + 13;
                while (v < line + llen && (*v == ' ' || *v == '\t')) v++;
                size_t vl = (size_t)((line + llen) - v);
                if (vl >= sizeof(out->content_type)) vl = sizeof(out->content_type) - 1;
                memcpy(out->content_type, v, vl);
                out->content_type[vl] = '\0';
            } else if (llen > 9 && strncasecmp(line, "Location:", 9) == 0 && redirect_loc) {
                const char* v = line + 9;
                while (v < line + llen && (*v == ' ' || *v == '\t')) v++;
                size_t vl = (size_t)((line + llen) - v);
                if (vl >= redirect_cap) vl = redirect_cap - 1;
                memcpy(redirect_loc, v, vl);
                redirect_loc[vl] = '\0';
            }
        }
        line_pos = le + 2;
    }

    const uint8_t* body_ptr = raw + hdr_end + 4;
    size_t body_avail = len - (hdr_end + 4);
    if (is_chunked) {
        if (!decode_chunked(body_ptr, body_avail, &out->body, &out->body_len)) {
            snprintf(out->error, sizeof(out->error), "failed to decode chunked HTTP body");
            free(raw);
            return false;
        }
    } else {
        size_t take = body_avail;
        if (content_len >= 0 && (size_t)content_len < take) take = (size_t)content_len;
        out->body = (uint8_t*)malloc(take + 1);
        if (!out->body) {
            snprintf(out->error, sizeof(out->error), "out of memory");
            free(raw);
            return false;
        }
        if (take > 0) memcpy(out->body, body_ptr, take);
        out->body[take] = '\0';
        out->body_len = take;
    }
    free(raw);
    return true;
}

bool ewok_http_get(const char* url, int timeout_ms, ewok_http_resp_t* out) {
    char cur[768];
    snprintf(cur, sizeof(cur), "%s", url ? url : "");
    for (int hop = 0; hop < 4; hop++) {
        char redir[768];
        if (!http_get_once(cur, timeout_ms, out, redir, sizeof(redir))) {
            return false;
        }
        if ((out->status == 301 || out->status == 302 || out->status == 307 || out->status == 308) &&
            redir[0] != '\0') {
            ewok_http_resp_free(out);
            snprintf(cur, sizeof(cur), "%s", redir);
            continue;
        }
        return true;
    }
    snprintf(out->error, sizeof(out->error), "too many HTTP redirects");
    return false;
}

/* ---- Streaming gzip (zlib) + POSIX ustar .tgz extractor ------------------- */

static uint64_t parse_octal(const char* s, size_t n) {
    uint64_t v = 0;
    for (size_t i = 0; i < n; i++) {
        if (s[i] == '\0' || s[i] == ' ') {
            if (v > 0) break;
            continue;
        }
        if (s[i] < '0' || s[i] > '7') break;
        v = (v << 3) | (uint64_t)(s[i] - '0');
    }
    return v;
}

static bool is_zero_block(const uint8_t blk[512]) {
    for (int i = 0; i < 512; i++) {
        if (blk[i] != 0) return false;
    }
    return true;
}

static bool is_safe_rel_path(const char* p) {
    if (!p || !p[0] || p[0] == '/') return false;
    const char* cur = p;
    while (*cur) {
        if (cur[0] == '.' && cur[1] == '.' && (cur[2] == '/' || cur[2] == '\0')) {
            return false;
        }
        const char* slash = strchr(cur, '/');
        if (!slash) break;
        cur = slash + 1;
    }
    return true;
}

static bool extract_tar_mem(const uint8_t* tar, size_t tar_len,
                            const char* dest_dir, bool strip_package_prefix,
                            char* err, size_t err_cap) {
    if (!ewok_mkdir_p(dest_dir, 0755)) {
        snprintf(err, err_cap, "failed to create destination dir '%s'", dest_dir);
        return false;
    }

    size_t pos = 0;
    int extracted = 0;
    while (pos + 512 <= tar_len) {
        const uint8_t* hdr = tar + pos;
        pos += 512;
        if (is_zero_block(hdr)) break;

        /* Verify ustar header checksum */
        uint64_t expected_sum = parse_octal((const char*)(hdr + 148), 8);
        uint64_t actual_sum = 0;
        for (int i = 0; i < 512; i++) {
            actual_sum += (i >= 148 && i < 156) ? (uint64_t)' ' : (uint64_t)hdr[i];
        }
        if (actual_sum != expected_sum) {
            snprintf(err, err_cap, "invalid tar header checksum at offset %zu", pos - 512);
            return false;
        }

        char name[256];
        char prefix[160];
        memcpy(name, hdr, 100);
        name[100] = '\0';
        memcpy(prefix, hdr + 345, 155);
        prefix[155] = '\0';

        char full_rel[384];
        if (prefix[0]) {
            snprintf(full_rel, sizeof(full_rel), "%s/%s", prefix, name);
        } else {
            snprintf(full_rel, sizeof(full_rel), "%s", name);
        }

        uint64_t fsize = parse_octal((const char*)(hdr + 124), 12);
        char typeflag = (char)hdr[156];
        size_t padded = (size_t)((fsize + 511u) & ~(uint64_t)511u);
        if (pos + padded > tar_len) {
            snprintf(err, err_cap, "truncated tar entry '%s'", full_rel);
            return false;
        }

        /* Skip PAX extended headers (type 'x'/'g') and symlinks for safety */
        if (typeflag == 'x' || typeflag == 'g' || typeflag == 'L') {
            pos += padded;
            continue;
        }

        const char* rel = full_rel;
        if (strncmp(rel, "./", 2) == 0) rel += 2;
        if (strip_package_prefix) {
            if (strncmp(rel, "package/", 8) == 0) {
                rel += 8;
            } else if (strcmp(rel, "package") == 0) {
                pos += padded;
                continue;
            }
        }
        if (!rel[0] || strcmp(rel, ".") == 0) {
            pos += padded;
            continue;
        }
        if (!is_safe_rel_path(rel)) {
            snprintf(err, err_cap, "unsafe path in tarball: '%s'", rel);
            return false;
        }

        char out_path[512];
        snprintf(out_path, sizeof(out_path), "%s/%s", dest_dir, rel);

        if (typeflag == '5' || rel[strlen(rel) - 1] == '/') {
            if (!ewok_mkdir_p(out_path, 0755)) {
                snprintf(err, err_cap, "failed to create dir '%s'", out_path);
                return false;
            }
        } else if (typeflag == '0' || typeflag == '\0') {
            /* Ensure parent directory exists */
            char parent[512];
            snprintf(parent, sizeof(parent), "%s", out_path);
            char* slash = strrchr(parent, '/');
            if (slash && slash > parent) {
                *slash = '\0';
                if (!ewok_mkdir_p(parent, 0755)) {
                    snprintf(err, err_cap, "failed to create parent dir '%s'", parent);
                    return false;
                }
            }
            if (!ewok_write_file(out_path, tar + pos, (size_t)fsize)) {
                snprintf(err, err_cap, "failed to write extracted file '%s'", out_path);
                return false;
            }
            extracted++;
        }
        pos += padded;
    }

    if (extracted == 0) {
        snprintf(err, err_cap, "tarball contained no regular files");
        return false;
    }
    return true;
}

bool ewok_extract_tgz_mem(const uint8_t* tgz_data, size_t tgz_len,
                          const char* dest_dir, bool strip_package_prefix,
                          char* err, size_t err_cap) {
    if (!tgz_data || tgz_len < 10) {
        snprintf(err, err_cap, "tarball is empty or too small");
        return false;
    }

    /* Check for gzip magic 0x1f 0x8b; also allow uncompressed .tar fallback */
    if (tgz_data[0] != 0x1f || tgz_data[1] != 0x8b) {
        return extract_tar_mem(tgz_data, tgz_len, dest_dir, strip_package_prefix, err, err_cap);
    }

#ifdef EWOK_NO_ZLIB
    snprintf(err, err_cap, "gzip decompression unavailable (built without zlib)");
    return false;
#else
    z_stream zs;
    memset(&zs, 0, sizeof(zs));
    if (inflateInit2(&zs, 16 + MAX_WBITS) != Z_OK) {
        snprintf(err, err_cap, "zlib inflateInit2 failed");
        return false;
    }

    size_t cap = tgz_len * 4;
    if (cap < 16384) cap = 16384;
    uint8_t* tar = (uint8_t*)malloc(cap);
    if (!tar) {
        inflateEnd(&zs);
        snprintf(err, err_cap, "out of memory decompressing tarball");
        return false;
    }

    zs.next_in = (Bytef*)(uintptr_t)tgz_data;
    zs.avail_in = (uInt)tgz_len;
    size_t out_len = 0;

    for (;;) {
        if (out_len + 8192 >= cap) {
            size_t ncap = cap * 2;
            if (ncap > (size_t)64 * 1024 * 1024) {
                free(tar);
                inflateEnd(&zs);
                snprintf(err, err_cap, "decompressed tarball exceeds 64 MB limit");
                return false;
            }
            uint8_t* nt = (uint8_t*)realloc(tar, ncap);
            if (!nt) {
                free(tar);
                inflateEnd(&zs);
                snprintf(err, err_cap, "out of memory expanding tarball");
                return false;
            }
            tar = nt;
            cap = ncap;
        }
        zs.next_out = tar + out_len;
        zs.avail_out = (uInt)(cap - out_len);
        int zrc = inflate(&zs, Z_NO_FLUSH);
        out_len = cap - zs.avail_out;
        if (zrc == Z_STREAM_END) break;
        if (zrc != Z_OK) {
            free(tar);
            inflateEnd(&zs);
            snprintf(err, err_cap, "gzip decompression failed (zlib=%d)", zrc);
            return false;
        }
    }
    inflateEnd(&zs);

    bool ok = extract_tar_mem(tar, out_len, dest_dir, strip_package_prefix, err, err_cap);
    free(tar);
    return ok;
#endif
}

bool ewok_extract_tgz_file(const char* tgz_path, const char* dest_dir,
                           bool strip_package_prefix,
                           char* err, size_t err_cap) {
    size_t len = 0;
    char* data = ewok_read_file(tgz_path, &len);
    if (!data) {
        snprintf(err, err_cap, "failed to read tarball '%s'", tgz_path);
        return false;
    }
    bool ok = ewok_extract_tgz_mem((const uint8_t*)data, len, dest_dir,
                                   strip_package_prefix, err, err_cap);
    free(data);
    return ok;
}
