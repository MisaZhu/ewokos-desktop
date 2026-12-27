/*
 * audiod — macOS CoreAudio-style System Audio Mixing Server for EwokOS
 *
 * Mounts /dev/audio and exclusively owns the single-client hardware backend
 * (/dev/sound0) at a unified 48 kHz stereo S16LE format. Multiple client
 * processes (Music, Cinema, system sounds, etc.) open /dev/audio concurrently
 * using the standard EwokOS PCM ioctl protocol (CTRL_PCM_DEV_HW,
 * CTRL_PCM_DEV_PRPARE, CTRL_PCM_BUF_AVAIL, write, close) at any sample rate
 * (8000..96000 Hz, mono or stereo, 16-bit S16LE).
 *
 * Each stream gets an isolated lock-free ring buffer + 16.16 fixed-point
 * linear resampler; audiod mixes all active streams with soft-knee limiting
 * and feeds /dev/sound0 smoothly so multiple apps play simultaneously without
 * preempting each other.
 */

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <fcntl.h>
#include <unistd.h>

#include <ewoksys/vdevice.h>
#include <ewoksys/proto.h>
#include <ewoksys/vfs.h>
#include <ewoksys/devcmd.h>
#include <ewoksys/klog.h>
#include <ewoksys/proc.h>
#include <ewoksys/kernel_tic.h>

#define CTRL_PCM_DEV_HW         0xF0
#define CTRL_PCM_DEV_HW_FREE    0xF1
#define CTRL_PCM_DEV_PRPARE     0xF2
#define CTRL_PCM_BUF_AVAIL      0xF3
#define CTRL_SND_SET_VOLUME     0xF7
#define CTRL_SND_GET_VOLUME     0xF8
#define CTRL_AUDIOD_STREAMS     0xF9
#define CTRL_AUDIOD_SET_OUTPUT  0xFA /* 0=auto, 1=hw(/dev/sound0), 2=bt(/dev/bt0) */
#define CTRL_AUDIOD_GET_OUTPUT  0xFB /* returns active: 0=none, 1=hw, 2=bt */

#define AUDIOD_OUT_AUTO         0
#define AUDIOD_OUT_HW           1
#define AUDIOD_OUT_BT           2

#define HW_DEV_PATH             "/dev/sound0"
#define BT_DEV_PATH             "/dev/bt0"
#define MIX_RATE                48000u
#define MIX_CHANNELS            2u
#define MIX_BIT_DEPTH           16u
#define MIX_FRAME_BYTES         4u
#define MIX_PERIOD_FRAMES       1024u
#define MIX_QUANTUM_FRAMES      512u
#define MIX_QUANTUM_BYTES       (MIX_QUANTUM_FRAMES * MIX_FRAME_BYTES)

#define MAX_STREAMS             16
#define RING_BYTES              32768u /* power of two (~170ms @ 48kHz stereo) */
#define RING_MASK               (RING_BYTES - 1u)

struct pcm_config {
    int bit_depth;
    int rate;
    int channels;
    int period_size;
    int period_count;
    int start_threshold;
    int stop_threshold;
};

typedef struct {
    bool     used;
    bool     configured;
    bool     prepared;
    int      owner_pid;
    uint32_t rate;
    uint32_t channels;
    uint32_t bit_depth;
    uint32_t frame_bytes;
    uint32_t step_fp;   /* 16.16 fixed-point source frames per output frame */
    uint32_t phase_fp;
    int16_t  cur_l, cur_r;
    int16_t  next_l, next_r;
    bool     have_cur;
    bool     have_next;
    uint32_t rpos;
    uint32_t wpos;
    uint64_t last_active_ms;
    uint8_t  ring[RING_BYTES];
} audio_stream_t;

static audio_stream_t g_streams[MAX_STREAMS];
static int            g_hw_fd = -1;
static bool           g_hw_configured = false;
static bool           g_hw_prepared = false;
static int            g_bt_fd = -1;
static bool           g_bt_active = false;
static int            g_output_pref = AUDIOD_OUT_AUTO;
static uint64_t       g_last_bt_probe_ms = 0;
static uint8_t        g_bt_pending[MIX_QUANTUM_BYTES];
static uint32_t       g_bt_pending_off = 0;
static uint32_t       g_bt_pending_len = 0;
static int            g_master_vol = 100;
static int32_t        g_cur_gain_q15 = 32768; /* smoothed Q15 gain (0..32768) */
static uint64_t       g_last_hw_retry_ms = 0;

/* Perceptual quadratic volume curve (0..100 -> Q15 0..32768):
 * 100% = 0 dB, 75% ≈ -5 dB, 50% ≈ -12 dB (half loudness), 25% ≈ -24 dB, 0% = mute. */
static inline int32_t vol_to_gain_q15(int vol) {
    if (vol <= 0) return 0;
    if (vol >= 100) return 32768;
    return (int32_t)(((int64_t)vol * (int64_t)vol * 32768ll) / 10000ll);
}

static inline uint64_t now_ms(void) {
    return kernel_tic_ms(0);
}

static inline uint32_t stream_buffered(const audio_stream_t* s) {
    return s->wpos - s->rpos;
}

static inline uint32_t stream_free(const audio_stream_t* s) {
    uint32_t used = stream_buffered(s);
    return used >= RING_BYTES ? 0u : (RING_BYTES - used);
}

static void stream_reset(audio_stream_t* s) {
    s->rpos = 0;
    s->wpos = 0;
    s->phase_fp = 0;
    s->cur_l = s->cur_r = 0;
    s->next_l = s->next_r = 0;
    s->have_cur = false;
    s->have_next = false;
}

static bool stream_pop_frame(audio_stream_t* s, int16_t* out_l, int16_t* out_r) {
    uint32_t fb = s->frame_bytes;
    if (fb == 0 || stream_buffered(s) < fb)
        return false;

    uint8_t tmp[4];
    for (uint32_t i = 0; i < fb && i < 4u; i++)
        tmp[i] = s->ring[(s->rpos + i) & RING_MASK];
    s->rpos += fb;

    int16_t l = (int16_t)((uint16_t)tmp[0] | ((uint16_t)tmp[1] << 8));
    int16_t r = (s->channels >= 2 && fb >= 4)
        ? (int16_t)((uint16_t)tmp[2] | ((uint16_t)tmp[3] << 8))
        : l;
    *out_l = l;
    *out_r = r;
    return true;
}

static audio_stream_t* find_stream(int owner_pid) {
    for (int i = 0; i < MAX_STREAMS; i++) {
        if (g_streams[i].used && g_streams[i].owner_pid == owner_pid)
            return &g_streams[i];
    }
    return NULL;
}

static audio_stream_t* alloc_stream(int owner_pid) {
    audio_stream_t* s = find_stream(owner_pid);
    if (s != NULL) {
        stream_reset(s);
        return s;
    }
    for (int i = 0; i < MAX_STREAMS; i++) {
        if (!g_streams[i].used) {
            memset(&g_streams[i], 0, sizeof(audio_stream_t));
            g_streams[i].used = true;
            g_streams[i].owner_pid = owner_pid;
            g_streams[i].rate = MIX_RATE;
            g_streams[i].channels = 2;
            g_streams[i].bit_depth = 16;
            g_streams[i].frame_bytes = 4;
            g_streams[i].step_fp = 1u << 16;
            g_streams[i].last_active_ms = now_ms();
            return &g_streams[i];
        }
    }
    return NULL;
}

/* ---- Hardware /dev/sound0 backend --------------------------------------- */

static void hw_close(void) {
    if (g_hw_fd >= 0) {
        proto_t in, out;
        PF->init(&in);
        PF->init(&out);
        (void)dev_cntl(HW_DEV_PATH, CTRL_PCM_DEV_HW_FREE, &in, &out);
        PF->clear(&in);
        PF->clear(&out);
        close(g_hw_fd);
        g_hw_fd = -1;
    }
    g_hw_configured = false;
    g_hw_prepared = false;
}

static bool hw_ensure_open(void) {
    if (g_hw_fd >= 0 && g_hw_configured)
        return true;

    uint64_t t = now_ms();
    if (g_last_hw_retry_ms != 0 && t - g_last_hw_retry_ms < 500)
        return false;
    g_last_hw_retry_ms = t;

    if (g_hw_fd < 0) {
        g_hw_fd = open(HW_DEV_PATH, O_WRONLY);
        if (g_hw_fd < 0)
            return false;
    }

    struct pcm_config cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.bit_depth = (int)MIX_BIT_DEPTH;
    cfg.rate = (int)MIX_RATE;
    cfg.channels = (int)MIX_CHANNELS;
    cfg.period_size = (int)MIX_PERIOD_FRAMES;
    cfg.period_count = 4;
    cfg.start_threshold = (int)MIX_PERIOD_FRAMES;
    cfg.stop_threshold = (int)(MIX_PERIOD_FRAMES * 4u);

    proto_t in, out;
    PF->init(&in)->add(&in, &cfg, sizeof(cfg));
    PF->init(&out);
    int ret = dev_cntl(HW_DEV_PATH, CTRL_PCM_DEV_HW, &in, &out);
    if (ret == 0) ret = proto_read_int(&out);
    PF->clear(&in);
    PF->clear(&out);

    if (ret != 0) {
        hw_close();
        return false;
    }

    g_hw_configured = true;
    g_hw_prepared = false;
    klog("audiod: hardware backend %s ready (%uHz %uch S16LE)\n",
         HW_DEV_PATH, MIX_RATE, MIX_CHANNELS);
    return true;
}

static bool hw_ensure_prepared(void) {
    if (!hw_ensure_open())
        return false;
    if (g_hw_prepared)
        return true;

    proto_t in, out;
    PF->init(&in);
    PF->init(&out);
    int ret = dev_cntl(HW_DEV_PATH, CTRL_PCM_DEV_PRPARE, &in, &out);
    if (ret == 0) ret = proto_read_int(&out);
    PF->clear(&in);
    PF->clear(&out);
    if (ret != 0)
        return false;

    g_hw_prepared = true;
    return true;
}

static int hw_avail_bytes(void) {
    if (!hw_ensure_prepared())
        return -1;
    proto_t in, out;
    PF->init(&in);
    PF->init(&out);
    int ret = dev_cntl(HW_DEV_PATH, CTRL_PCM_BUF_AVAIL, &in, &out);
    if (ret == 0) ret = proto_read_int(&out);
    PF->clear(&in);
    PF->clear(&out);
    return ret;
}

/* ---- Bluetooth A2DP (/dev/bt0) backend ---------------------------------- */

static void bt_audio_close(void) {
    if (g_bt_fd >= 0) {
        close(g_bt_fd);
        g_bt_fd = -1;
    }
    g_bt_active = false;
    g_bt_pending_off = 0;
    g_bt_pending_len = 0;
}

static void bt_audio_probe(bool force) {
    uint64_t t = now_ms();
    if (!force && g_last_bt_probe_ms != 0 && (t - g_last_bt_probe_ms) < 500u)
        return;
    g_last_bt_probe_ms = t;

    if (access(BT_DEV_PATH, F_OK) != 0) {
        if (g_bt_active || g_bt_fd >= 0)
            bt_audio_close();
        return;
    }

    char* reply = dev_cmd(BT_DEV_PATH, "a2dp_state");
    bool active = (reply != NULL && strstr(reply, "active=1") != NULL);
    if (reply != NULL)
        free(reply);

    if (active) {
        if (g_bt_fd < 0) {
            g_bt_fd = open(BT_DEV_PATH, O_WRONLY);
            if (g_bt_fd < 0) {
                g_bt_active = false;
                return;
            }
        }
        if (!g_bt_active) {
            g_bt_pending_off = 0;
            g_bt_pending_len = 0;
            klog("audiod: switched audio output -> Bluetooth A2DP (%s)\n", BT_DEV_PATH);
        }
        g_bt_active = true;
    } else if (g_bt_active) {
        klog("audiod: Bluetooth A2DP disconnected, falling back -> %s\n", HW_DEV_PATH);
        bt_audio_close();
    }
}

static bool use_bt_output(void) {
    if (g_output_pref == AUDIOD_OUT_HW)
        return false;
    return g_bt_active && g_bt_fd >= 0;
}

/* Soft-knee limiter: transparent up to +/-24576, smooth saturation above. */
static inline int16_t soft_limit(int32_t v) {
    if (v >= -24576 && v <= 24576)
        return (int16_t)v;
    int32_t sign = v < 0 ? -1 : 1;
    int32_t av = v < 0 ? -v : v;
    int32_t over = av - 24576;
    int32_t comp = 24576 + (int32_t)(((int64_t)over * 8191) / (over + 8191));
    if (comp > 32767) comp = 32767;
    return (int16_t)(sign * comp);
}

/* ---- vdevice callbacks -------------------------------------------------- */

static int audiod_open(vdevice_t* dev, int fd, int from_pid, fsinfo_t* info,
        int oflag, void* p) {
    (void)dev; (void)fd; (void)info; (void)oflag; (void)p;
    int owner = proc_getpid_or_raw(from_pid);
    audio_stream_t* s = alloc_stream(owner);
    if (s == NULL)
        return -1;
    return 0;
}

static int audiod_close(vdevice_t* dev, int fd, int from_pid, uint32_t node,
        fsinfo_t* info, void* p) {
    (void)dev; (void)fd; (void)node; (void)info; (void)p;
    int owner = proc_getpid_or_raw(from_pid);
    audio_stream_t* s = find_stream(owner);
    if (s != NULL) {
        s->used = false;
        s->configured = false;
        s->prepared = false;
    }
    return 0;
}

static int audiod_write(vdevice_t* dev, int fd, int from_pid, fsinfo_t* info,
        const void* buf, int size, off_t offset, void* p) {
    (void)dev; (void)fd; (void)info; (void)offset; (void)p;
    if (buf == NULL || size <= 0)
        return 0;

    int owner = proc_getpid_or_raw(from_pid);
    audio_stream_t* s = find_stream(owner);
    if (s == NULL || !s->configured)
        return -1;

    uint32_t avail = stream_free(s);
    uint32_t fb = s->frame_bytes ? s->frame_bytes : 4u;
    uint32_t req = (uint32_t)size;
    if (req > avail)
        req = avail;
    req = (req / fb) * fb;
    if (req == 0)
        return 0;

    const uint8_t* src = (const uint8_t*)buf;
    uint32_t pos = s->wpos & RING_MASK;
    uint32_t first = RING_BYTES - pos;
    if (first >= req) {
        memcpy(s->ring + pos, src, req);
    } else {
        memcpy(s->ring + pos, src, first);
        memcpy(s->ring, src + first, req - first);
    }
    s->wpos += req;
    s->prepared = true;
    s->last_active_ms = now_ms();
    return (int)req;
}

static int audiod_dcntl(vdevice_t* dev, int from_pid, int cmd, proto_t* in,
        proto_t* ret, void* p) {
    (void)dev; (void)p;
    int owner = proc_getpid_or_raw(from_pid);
    audio_stream_t* s = find_stream(owner);
    int result = 0;

    switch (cmd) {
    case CTRL_PCM_DEV_HW: {
        if (s == NULL) {
            result = -1;
            break;
        }
        struct pcm_config cfg;
        memset(&cfg, 0, sizeof(cfg));
        proto_read_to(in, &cfg, sizeof(cfg));
        if (cfg.rate < 8000 || cfg.rate > 96000) cfg.rate = (int)MIX_RATE;
        if (cfg.channels < 1 || cfg.channels > 2) cfg.channels = 2;
        if (cfg.bit_depth != 16) cfg.bit_depth = 16;

        s->rate = (uint32_t)cfg.rate;
        s->channels = (uint32_t)cfg.channels;
        s->bit_depth = 16u;
        s->frame_bytes = s->channels * 2u;
        s->step_fp = (uint32_t)((((uint64_t)s->rate) << 16) / MIX_RATE);
        if (s->step_fp == 0) s->step_fp = 1u << 16;
        stream_reset(s);
        s->configured = true;
        s->prepared = false;
        s->last_active_ms = now_ms();
        result = 0;
        break;
    }
    case CTRL_PCM_DEV_HW_FREE:
        if (s != NULL) {
            stream_reset(s);
            s->configured = false;
            s->prepared = false;
        }
        result = 0;
        break;
    case CTRL_PCM_DEV_PRPARE:
        if (s == NULL || !s->configured) {
            result = -1;
        } else {
            s->prepared = true;
            result = 0;
        }
        break;
    case CTRL_PCM_BUF_AVAIL:
        if (s == NULL || !s->configured) {
            result = -1;
        } else {
            result = (int)stream_free(s);
        }
        break;
    case CTRL_SND_SET_VOLUME: {
        int vol = proto_read_int(in);
        if (vol < 0) vol = 0;
        if (vol > 100) vol = 100;
        g_master_vol = vol;
        result = 0;
        break;
    }
    case CTRL_SND_GET_VOLUME:
        result = g_master_vol;
        break;
    case CTRL_AUDIOD_STREAMS: {
        int cnt = 0;
        for (int i = 0; i < MAX_STREAMS; i++) {
            if (g_streams[i].used && g_streams[i].configured) cnt++;
        }
        result = cnt;
        break;
    }
    case CTRL_AUDIOD_SET_OUTPUT: {
        int mode = proto_read_int(in);
        if (mode < AUDIOD_OUT_AUTO || mode > AUDIOD_OUT_BT)
            mode = AUDIOD_OUT_AUTO;
        g_output_pref = mode;
        bt_audio_probe(true);
        result = 0;
        break;
    }
    case CTRL_AUDIOD_GET_OUTPUT: {
        bt_audio_probe(false);
        if (use_bt_output())
            result = AUDIOD_OUT_BT;
        else if (g_hw_fd >= 0 || hw_ensure_open())
            result = AUDIOD_OUT_HW;
        else
            result = 0;
        break;
    }
    default:
        result = -1;
        break;
    }

    PF->addi(ret, result);
    return 0;
}

/* ---- Software Mixer Pump ------------------------------------------------ */

static int audiod_loop_step(vdevice_t* dev, void* p) {
    (void)dev; (void)p;

    bt_audio_probe(false);
    bool bt_out = use_bt_output();

    /* Flush any backpressured Bluetooth A2DP quantum first so zero PCM frames are lost. */
    if (bt_out && g_bt_pending_len > g_bt_pending_off) {
        int rem = (int)(g_bt_pending_len - g_bt_pending_off);
        int wr = (int)write(g_bt_fd, g_bt_pending + g_bt_pending_off, (size_t)rem);
        if (wr < 0) {
            bt_audio_close();
            bt_out = false;
        } else if (wr < rem) {
            g_bt_pending_off += (uint32_t)wr;
            usleep(3000);
            return 0;
        } else {
            g_bt_pending_off = 0;
            g_bt_pending_len = 0;
        }
    }

    bool any_ready = false;
    for (int i = 0; i < MAX_STREAMS; i++) {
        audio_stream_t* s = &g_streams[i];
        if (!s->used || !s->configured) continue;
        if (stream_buffered(s) >= s->frame_bytes) {
            any_ready = true;
            break;
        }
    }

    if (!any_ready) {
        usleep(12000);
        return 0;
    }

    int max_chunks = 1;
    if (!bt_out) {
        int avail = hw_avail_bytes();
        if (avail < (int)MIX_QUANTUM_BYTES) {
            usleep(3000);
            return 0;
        }
        max_chunks = avail / (int)MIX_QUANTUM_BYTES;
        if (max_chunks > 2) max_chunks = 2;
    }

    static int32_t acc[MIX_QUANTUM_FRAMES * 2];
    static int16_t out_pcm[MIX_QUANTUM_FRAMES * 2];

    for (int c = 0; c < max_chunks; c++) {
        memset(acc, 0, sizeof(acc));
        int active_in_chunk = 0;

        for (int i = 0; i < MAX_STREAMS; i++) {
            audio_stream_t* s = &g_streams[i];
            if (!s->used || !s->configured) continue;
            if (!s->have_cur && stream_buffered(s) < s->frame_bytes) continue;

            if (!s->have_cur) {
                if (!stream_pop_frame(s, &s->cur_l, &s->cur_r))
                    continue;
                s->have_cur = true;
            }
            if (!s->have_next) {
                if (stream_pop_frame(s, &s->next_l, &s->next_r)) {
                    s->have_next = true;
                } else {
                    s->next_l = s->cur_l;
                    s->next_r = s->cur_r;
                }
            }

            active_in_chunk++;
            uint32_t step = s->step_fp;
            uint32_t phase = s->phase_fp;
            bool underrun = false;

            for (uint32_t f = 0; f < MIX_QUANTUM_FRAMES; f++) {
                uint32_t frac = phase & 0xFFFFu;
                int32_t sl = s->cur_l + (int32_t)((((int64_t)(s->next_l - s->cur_l)) * (int64_t)frac) >> 16);
                int32_t sr = s->cur_r + (int32_t)((((int64_t)(s->next_r - s->cur_r)) * (int64_t)frac) >> 16);
                acc[f * 2]     += sl;
                acc[f * 2 + 1] += sr;

                phase += step;
                uint32_t adv = phase >> 16;
                phase &= 0xFFFFu;
                while (adv > 0) {
                    if (s->have_next) {
                        s->cur_l = s->next_l;
                        s->cur_r = s->next_r;
                        s->have_next = false;
                    }
                    int16_t nl, nr;
                    if (stream_pop_frame(s, &nl, &nr)) {
                        s->next_l = nl;
                        s->next_r = nr;
                        s->have_next = true;
                    } else {
                        /* Hold last sample gently to avoid clicks at end-of-buffer. */
                        s->cur_l = (int16_t)(s->cur_l >> 1);
                        s->cur_r = (int16_t)(s->cur_r >> 1);
                        s->next_l = 0;
                        s->next_r = 0;
                        underrun = true;
                        break;
                    }
                    adv--;
                }
                if (underrun) {
                    if (s->cur_l == 0 && s->cur_r == 0) {
                        s->have_cur = false;
                        break;
                    }
                }
            }
            s->phase_fp = phase;
        }

        if (active_in_chunk == 0)
            break;

        int32_t target_gain = vol_to_gain_q15(g_master_vol);
        int32_t cur_gain = g_cur_gain_q15;
        for (uint32_t f = 0; f < MIX_QUANTUM_FRAMES; f++) {
            /* Smoothly slew gain per frame (~10ms full sweep @ 48kHz) to eliminate zipper noise. */
            int32_t diff = target_gain - cur_gain;
            if (diff > 64) cur_gain += 64;
            else if (diff < -64) cur_gain -= 64;
            else cur_gain = target_gain;

            int32_t vl = (int32_t)(((int64_t)acc[f * 2u] * (int64_t)cur_gain) >> 15);
            int32_t vr = (int32_t)(((int64_t)acc[f * 2u + 1u] * (int64_t)cur_gain) >> 15);
            out_pcm[f * 2u]      = soft_limit(vl);
            out_pcm[f * 2u + 1u] = soft_limit(vr);
        }
        g_cur_gain_q15 = cur_gain;

        if (bt_out) {
            int wr = (int)write(g_bt_fd, out_pcm, MIX_QUANTUM_BYTES);
            if (wr < 0) {
                bt_audio_close();
                break;
            }
            if (wr < (int)MIX_QUANTUM_BYTES) {
                memcpy(g_bt_pending, (const uint8_t*)out_pcm + wr,
                       MIX_QUANTUM_BYTES - (uint32_t)wr);
                g_bt_pending_off = 0;
                g_bt_pending_len = MIX_QUANTUM_BYTES - (uint32_t)wr;
                break;
            }
        } else {
            int wr = (int)write(g_hw_fd, out_pcm, MIX_QUANTUM_BYTES);
            if (wr < 0) {
                g_hw_prepared = false;
                break;
            }
        }
    }

    usleep(3000);
    return 0;
}

int main(int argc, char** argv) {
    const char* mnt = argc > 1 ? argv[1] : "/dev/audio";

    memset(g_streams, 0, sizeof(g_streams));
    (void)hw_ensure_open();

    vdevice_t dev;
    memset(&dev, 0, sizeof(vdevice_t));
    strcpy(dev.desc, "audiod");
    dev.open = audiod_open;
    dev.close = audiod_close;
    dev.write = audiod_write;
    dev.dev_cntl = audiod_dcntl;
    dev.loop_step = audiod_loop_step;

    klog("audiod: mounted %s (CoreAudio-style multi-stream mixer -> %s / %s @ %uHz)\n",
         mnt, HW_DEV_PATH, BT_DEV_PATH, MIX_RATE);
    device_run(&dev, mnt, FS_TYPE_CHAR, 0666, false);
    bt_audio_close();
    hw_close();
    return 0;
}
