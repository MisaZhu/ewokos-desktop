#!/usr/bin/env bash
# Build a board-local patched /drivers/raspix/hdmi_soundd for Raspberry Pi Zero 2 W
# WITHOUT modifying upstream EwokOS sources ($(EWOKOS_DIR)).
#
# Why this patch is required on Raspberry Pi Zero 2 W (BCM2710A1 / BCM2837):
#   1. Upstream `hdmi_soundd.c` hardcodes `hsm = max(120 MHz, pixel_clock * 1.01)`
#      when programming `VC4_HD_MAI_SMP`, writing `N=2500, M=0` for 48 kHz.
#      On Pi Zero 2 W, VideoCore firmware actually runs `CM_HSM` from `PLLD_PER`
#      (500 MHz) / 3.0546875 = 163,682,864 Hz, so `MAI_SMP = 2500` clocks MAI at
#      65,473 Hz (+36.4% too fast!), breaking HDMI audio lock and causing silent
#      output / constant DMA starvation.
#   2. Upstream `audio_measure_pixel_clock()` sleeps 100 ms and counts integer
#      `FRAME_COUNT` ticks (e.g. df=6 -> 59.60 Hz), producing `CTS = 73760`
#      instead of exact CEA 720p60 `74250` (-6600 ppm error, outside HDMI 1.4b
#      +/-1000 ppm audio clock regeneration tolerance).
#   3. `VC4_HDMI_AUDIO_PACKET_CONFIG` sets `B_FRAME_IDENTIFIER = 0x8`, yet
#      `iec958_subframe()` leaves bits[3:0] = 0x0 and channel status bit 30 = 0
#      on every frame, so strict HDMI sinks never lock onto the 192-frame
#      IEC60958 Channel Status block.
#
# This patch:
#   - Reads the real BCM2835/BCM2837 HSM clock from Clock Manager MMIO
#     (`CM_HSMCTL`/`CM_HSMDIV` + `A2W_PLLD_*`) so `MAI_SMP` hits exact sample rate.
#   - Queries exact HDMI pixel clock via VideoCore Mailbox (`GET_CLOCK_RATE`
#     clock_id=9 PIXEL) with standard-rate snapping fallback (exact 0 ppm CTS).
#   - Emits spec-compliant 192-frame IEC60958 subframes with `B=0x8` preamble on
#     frame 0 Left, `M=0x2` on frames 1..191 Left, `W=0x4` on Right, consumer
#     LPCM Channel Status (bit 30), and even parity (bit 31).
#   - Clears stale MAI underflow/overflow/dlate flags right before DMA start.
set -euo pipefail

: "${EWOKOS_DIR:?EWOKOS_DIR must be set}"
: "${EWOKOS_SDK:?EWOKOS_SDK must be set}"
: "${EWOK_OUT:?EWOK_OUT must be set}"

CC="${EWOK_CC:-aarch64-none-elf-gcc}"
LD="${EWOK_LD:-aarch64-none-elf-ld}"

UPSTREAM_DIR="${EWOKOS_DIR}/hardwares/raspix/system/drivers/hdmi_soundd"
WORK_DIR="${EWOK_OUT}/hdmi-soundd-src"
OUT_BIN="${EWOK_OUT}/hdmi_soundd"

if [ ! -f "${UPSTREAM_DIR}/hdmi_soundd.c" ] || [ ! -f "${UPSTREAM_DIR}/hdmi_regs.h" ]; then
    echo "ERROR: upstream raspix hdmi_soundd sources missing at ${UPSTREAM_DIR}." >&2
    exit 1
fi

rm -rf "${WORK_DIR}"
mkdir -p "${WORK_DIR}"
cp "${UPSTREAM_DIR}/hdmi_soundd.c" "${WORK_DIR}/hdmi_soundd.c"
cp "${UPSTREAM_DIR}/hdmi_regs.h" "${WORK_DIR}/hdmi_regs.h"

python3 - "${WORK_DIR}/hdmi_soundd.c" <<'PY'
import sys

p = sys.argv[1]
s = open(p, "r", encoding="utf-8").read()

# 1. Include klog + bcm283x mailbox headers
inc_old = '#include "hdmi_regs.h"\n'
inc_new = (
    '#include <ewoksys/klog.h>\n'
    '#include <arch/bcm283x/mailbox.h>\n'
    '#include "hdmi_regs.h"\n'
)
assert s.count(inc_old) == 1, "inc anchor not found"
s = s.replace(inc_old, inc_new, 1)

# 2. Add IEC60958 192-frame block index & 24-byte consumer channel status to snd_dev_t
snd_old = '    uint64_t pixel_clock_hz;\n'
snd_new = (
    '    uint64_t pixel_clock_hz;\n'
    '    uint64_t hsm_clock_hz;\n'
    '    uint32_t iec958_frame_idx;\n'
    '    uint8_t  iec958_cs[24];\n'
)
assert s.count(snd_old) == 1, "snd_dev_t anchor not found"
s = s.replace(snd_old, snd_new, 1)

# 3. Replace audio_measure_pixel_clock + audio_set_mai_clock with real hardware clock probes
old_clk_block = '''static uint64_t audio_measure_pixel_clock(void) {
    /* The video mode is fixed for the session, so a successful frame-counter
     * measurement is cached: it avoids a ~100ms usleep inside the IPC handler
     * on every CTRL_PCM_DEV_HW. A mode-not-up result is deliberately NOT
     * cached, so a display that comes up later is measured correctly. */
    static uint64_t cached = 0;
    uint32_t htotal = 0, vtotal = 0;
    uint32_t f0, f1, t0, t1, dt, df;
    uint64_t pixel;

    if (cached != 0) {
        return cached;
    }

    audio_read_video_timings(&htotal, &vtotal);
    if (htotal < 100 || htotal > 8192 || vtotal < 100 || vtotal > 8192) {
        return HDMI_DEFAULT_PIXEL_CLOCK_HZ;
    }

    f0 = hdreg_rd(_board->off_frame_count);
    t0 = audio_now_usec();
    usleep(HDMI_REFRESH_PROBE_US);
    f1 = hdreg_rd(_board->off_frame_count);
    t1 = audio_now_usec();

    dt = t1 - t0;
    df = f1 - f0;
    if (dt == 0 || df == 0) {
        /* Frame counter not advancing: assume a standard 60Hz mode. */
        pixel = (uint64_t)htotal * (uint64_t)vtotal * HDMI_DEFAULT_REFRESH_HZ;
        return pixel;
    }

    /* refresh_hz = df * 1e6 / dt ; pixel = htotal * vtotal * refresh_hz */
    pixel = (uint64_t)htotal * (uint64_t)vtotal * (uint64_t)df * 1000000ULL;
    pixel /= (uint64_t)dt;
    if (pixel < 1000000ULL || pixel > 600000000ULL) {
        pixel = (uint64_t)htotal * (uint64_t)vtotal * HDMI_DEFAULT_REFRESH_HZ;
    }
    cached = pixel;
    return pixel;
}'''

new_clk_block = '''typedef struct {
    uint32_t buf_size;
    uint32_t code;
    uint32_t tag_id;
    uint32_t val_buf_size;
    uint32_t val_len;
    uint32_t clock_id;
    uint32_t rate_hz;
    uint32_t end_tag;
} __attribute__((aligned(16))) hdmi_mbox_clk_t;

static uint64_t hdmi_mbox_get_clock_hz(uint32_t clock_id) {
    static const uint32_t aliases[2] = { 0x40000000u, 0xC0000000u };
    ewokos_addr_t va = dma_alloc(sizeof(hdmi_mbox_clk_t));
    if (va == 0)
        return 0;
    hdmi_mbox_clk_t* req = (hdmi_mbox_clk_t*)(uintptr_t)va;
    uint32_t phys = (uint32_t)dma_phy_addr(va);
    uint64_t rate = 0;

    if (phys != 0) {
        for (int a = 0; a < 2; a++) {
            memset(req, 0, sizeof(*req));
            req->buf_size = sizeof(*req);
            req->code = 0u;
            req->tag_id = 0x00030002u; /* GET_CLOCK_RATE */
            req->val_buf_size = 8u;
            req->val_len = 4u;
            req->clock_id = clock_id;
            req->rate_hz = 0u;
            req->end_tag = 0u;
            mail_message_t msg;
            memset(&msg, 0, sizeof(msg));
            msg.channel = PROPERTY_CHANNEL;
            msg.data = (phys + aliases[a]) >> 4;
            if (bcm283x_mailbox_call_timeout(&msg, 0) == 0 &&
                    req->code == 0x80000000u &&
                    (req->val_len & 0x80000000u) != 0u &&
                    req->rate_hz > 0u) {
                rate = (uint64_t)req->rate_hz;
                break;
            }
        }
    }
    dma_free(va);
    return rate;
}

/* Read actual BCM2835/BCM2837 HSM clock directly from Clock Manager + A2W PLLD. */
static uint64_t audio_read_hsm_clock_hz(uint64_t pixel_clock) {
    if (!_board->pi4) {
        uint32_t ctl = *(volatile uint32_t*)(_mmio_base + 0x101088u);
        uint32_t div = *(volatile uint32_t*)(_mmio_base + 0x10108cu);
        uint32_t src = ctl & 0xFu;
        uint32_t divi = (div >> 12) & 0xFFFu;
        uint32_t divf = div & 0xFFFu;
        uint64_t div_fp = ((uint64_t)divi << 12) | (uint64_t)divf;

        if ((ctl & (1u << 4)) != 0u && div_fp > 0u) {
            uint64_t parent_hz = 0;
            if (src == 1u) {
                parent_hz = 19200000ULL;
            } else if (src == 6u) {
                /* PLLD_PER: VCO = 19.2MHz * (ndiv + frac / 2^20) / pdiv, / per_div */
                uint32_t pctrl = *(volatile uint32_t*)(_mmio_base + 0x102120u);
                uint32_t pfrac = *(volatile uint32_t*)(_mmio_base + 0x102220u);
                uint32_t pper  = *(volatile uint32_t*)(_mmio_base + 0x102520u);
                uint32_t pdiv  = (pctrl >> 12) & 0x7u;
                uint32_t ndiv  = pctrl & 0x3FFu;
                uint32_t frac  = pfrac & 0xFFFFFu;
                uint32_t per_d = pper & 0xFFu;
                if (pdiv > 0u && ndiv > 0u && per_d > 0u) {
                    uint64_t mult_q20 = ((uint64_t)ndiv << 20) | (uint64_t)frac;
                    uint64_t vco_hz = (19200000ULL * mult_q20) / ((uint64_t)pdiv << 20);
                    /* Account for 2x VCO prescaler if ANA1 PRSTN bit is set or VCO < 600MHz. */
                    if (vco_hz < 600000000ULL)
                        vco_hz *= 2ULL;
                    parent_hz = vco_hz / (uint64_t)per_d;
                } else {
                    parent_hz = 500000000ULL;
                }
            }
            if (parent_hz > 0ULL) {
                uint64_t hsm = (parent_hz << 12) / div_fp;
                if (hsm >= 50000000ULL && hsm <= 400000000ULL) {
                    return hsm;
                }
            }
        }
        /* Query VideoCore mailbox HDMI clock (id 13) as secondary source. */
        uint64_t mb_hsm = hdmi_mbox_get_clock_hz(13u);
        if (mb_hsm >= 50000000ULL && mb_hsm <= 400000000ULL)
            return mb_hsm;
        return 163682864ULL;
    }

    uint64_t hsm = pixel_clock + (pixel_clock / 100ULL);
    if (hsm < HDMI_HSM_MIN_CLOCK_FREQ) {
        hsm = HDMI_HSM_MIN_CLOCK_FREQ;
    }
    return hsm;
}

static uint32_t snap_standard_refresh_hz(uint32_t est_milli_hz) {
    static const uint32_t std_hz[] = { 24u, 25u, 30u, 50u, 60u, 75u };
    for (size_t i = 0; i < sizeof(std_hz) / sizeof(std_hz[0]); i++) {
        uint32_t target = std_hz[i] * 1000u;
        uint32_t diff = est_milli_hz > target ? (est_milli_hz - target) : (target - est_milli_hz);
        if (diff <= 1500u)
            return std_hz[i];
    }
    return 0u;
}

static uint64_t audio_measure_pixel_clock(void) {
    static uint64_t cached = 0;
    uint32_t htotal = 0, vtotal = 0;
    uint32_t f0, f1, t0, t1, dt, df;
    uint64_t pixel;

    if (cached != 0) {
        return cached;
    }

    /* Prefer exact VideoCore firmware PIXEL clock (clock_id = 9). */
    pixel = hdmi_mbox_get_clock_hz(9u);
    if (pixel >= 10000000ULL && pixel <= 600000000ULL) {
        cached = pixel;
        return pixel;
    }

    audio_read_video_timings(&htotal, &vtotal);
    if (htotal < 100 || htotal > 8192 || vtotal < 100 || vtotal > 8192) {
        return HDMI_DEFAULT_PIXEL_CLOCK_HZ;
    }

    f0 = hdreg_rd(_board->off_frame_count);
    t0 = audio_now_usec();
    usleep(HDMI_REFRESH_PROBE_US);
    f1 = hdreg_rd(_board->off_frame_count);
    t1 = audio_now_usec();

    dt = t1 - t0;
    df = f1 - f0;
    if (dt == 0 || df == 0) {
        pixel = (uint64_t)htotal * (uint64_t)vtotal * HDMI_DEFAULT_REFRESH_HZ;
        return pixel;
    }

    /* Snap coarse 100ms frame-count estimate to exact standard CEA refresh rate
     * so CTS stays within 0 ppm instead of suffering +/-6600 ppm integer quantization. */
    uint32_t est_milli_hz = (uint32_t)(((uint64_t)df * 1000000000ULL) / (uint64_t)dt);
    uint32_t snapped_hz = snap_standard_refresh_hz(est_milli_hz);
    if (snapped_hz != 0u) {
        pixel = (uint64_t)htotal * (uint64_t)vtotal * (uint64_t)snapped_hz;
    } else {
        pixel = (uint64_t)htotal * (uint64_t)vtotal * (uint64_t)df * 1000000ULL;
        pixel /= (uint64_t)dt;
    }
    if (pixel < 1000000ULL || pixel > 600000000ULL) {
        pixel = (uint64_t)htotal * (uint64_t)vtotal * HDMI_DEFAULT_REFRESH_HZ;
    }
    cached = pixel;
    return pixel;
}'''
assert s.count(old_clk_block) == 1, "audio_measure_pixel_clock anchor not found"
s = s.replace(old_clk_block, new_clk_block, 1)

# 4. Use real HSM clock inside audio_set_mai_clock
old_mai_clk = '''static void audio_set_mai_clock(unsigned int samplerate, uint64_t pixel_clock) {
    uint64_t hsm;
    unsigned long n = 1, m = 1;

    /* HSM clock floor used by vc4: hsm = max(120MHz, tmds_char_rate * 1.01). */
    hsm = pixel_clock + (pixel_clock / 100ULL);
    if (hsm < HDMI_HSM_MIN_CLOCK_FREQ) {
        hsm = HDMI_HSM_MIN_CLOCK_FREQ;
    }

    rational_best_approximation((unsigned long)hsm, samplerate,
            VC4_HD_MAI_SMP_N_MASK >> VC4_HD_MAI_SMP_N_SHIFT,
            (VC4_HD_MAI_SMP_M_MASK >> VC4_HD_MAI_SMP_M_SHIFT) + 1,
            &n, &m);
    if (m == 0) {
        m = 1;
    }
    hdreg_wr(_board->off_mai_smp,
            ((n << VC4_HD_MAI_SMP_N_SHIFT) & VC4_HD_MAI_SMP_N_MASK) |
            ((m - 1) & VC4_HD_MAI_SMP_M_MASK));
}'''

new_mai_clk = '''static void audio_set_mai_clock(unsigned int samplerate, uint64_t pixel_clock) {
    uint64_t hsm = audio_read_hsm_clock_hz(pixel_clock);
    unsigned long n = 1, m = 1;

    _snd.hsm_clock_hz = hsm;
    rational_best_approximation((unsigned long)hsm, samplerate,
            VC4_HD_MAI_SMP_N_MASK >> VC4_HD_MAI_SMP_N_SHIFT,
            (VC4_HD_MAI_SMP_M_MASK >> VC4_HD_MAI_SMP_M_SHIFT) + 1,
            &n, &m);
    if (m == 0) {
        m = 1;
    }
    uint32_t smp = (uint32_t)(((n << VC4_HD_MAI_SMP_N_SHIFT) & VC4_HD_MAI_SMP_N_MASK) |
            ((m - 1) & VC4_HD_MAI_SMP_M_MASK));
    hdreg_wr(_board->off_mai_smp, smp);
    klog("hdmi_soundd: rate=%u pix=%llu hsm=%llu mai_smp=0x%08x (n=%lu m=%lu)\\n",
            samplerate, (unsigned long long)pixel_clock, (unsigned long long)hsm,
            smp, n, m);
}'''
assert s.count(old_mai_clk) == 1, "audio_set_mai_clock anchor not found"
s = s.replace(old_mai_clk, new_mai_clk, 1)

# 5. Spec-compliant 192-frame IEC60958 subframe encoder (B=0x8 preamble + channel status + parity)
old_iec = '''static uint32_t iec958_subframe(int32_t s32) {
    uint32_t w = ((uint32_t)s32 >> 4) & 0x0FFFFFF0u;  /* sample into bits[27:4] */
    uint32_t v = (w >> 4) & 0x07FFFFFFu;              /* bits[30:4] */

    v ^= v >> 16;
    v ^= v >> 8;
    v ^= v >> 4;
    v ^= v >> 2;
    v ^= v >> 1;
    if (v & 1u) {
        w |= (1u << 31);  /* even parity over bits[4..31] */
    }
    return w;
}'''

new_iec = '''static void iec958_init_channel_status(int rate, int bit_depth) {
    uint8_t fs_code;
    uint8_t wl_code;

    memset(_snd.iec958_cs, 0, sizeof(_snd.iec958_cs));
    /* Byte 0: Consumer (bit0=0), LPCM (bit1=0), no copyright (bit2=1), no pre-emphasis. */
    _snd.iec958_cs[0] = 0x04u;
    switch (rate) {
    case 44100:  fs_code = 0x00u; break;
    case 48000:  fs_code = 0x02u; break;
    case 32000:  fs_code = 0x03u; break;
    case 88200:  fs_code = 0x08u; break;
    case 96000:  fs_code = 0x0Au; break;
    case 176400: fs_code = 0x0Cu; break;
    case 192000: fs_code = 0x0Eu; break;
    default:     fs_code = 0x01u; break;
    }
    _snd.iec958_cs[3] = fs_code;
    switch (bit_depth) {
    case 16: wl_code = 0x02u; break; /* 16-bit (max 20-bit) */
    case 20: wl_code = 0x0Au; break;
    case 24: wl_code = 0x0Bu; break; /* 24-bit (max 24-bit) */
    default: wl_code = 0x02u; break;
    }
    _snd.iec958_cs[4] = wl_code;
    _snd.iec958_frame_idx = 0u;
}

static inline uint32_t iec958_subframe_ex(int32_t s32, uint32_t frame_idx, bool is_right) {
    uint32_t w = ((uint32_t)s32 >> 4) & 0x0FFFFFF0u;  /* sample into bits[27:4] */
    if (((_snd.iec958_cs[frame_idx >> 3] >> (frame_idx & 7u)) & 1u) != 0u) {
        w |= (1u << 30);  /* C: IEC60958 channel status bit */
    }
    uint32_t v = (w >> 4) & 0x07FFFFFFu;              /* bits[30:4] */

    v ^= v >> 16;
    v ^= v >> 8;
    v ^= v >> 4;
    v ^= v >> 2;
    v ^= v >> 1;
    if (v & 1u) {
        w |= (1u << 31);  /* even parity over bits[4..31] */
    }
    /* Preamble in bits[3:0]: B=0x8 on frame 0 Left (matches B_FRAME_IDENTIFIER=0x8),
     * M=0x2 on frames 1..191 Left, W=0x4 on Right. */
    if (is_right) {
        w |= 0x4u;
    } else if (frame_idx == 0u) {
        w |= 0x8u;
    } else {
        w |= 0x2u;
    }
    return w;
}'''
assert s.count(old_iec) == 1, "iec958_subframe anchor not found"
s = s.replace(old_iec, new_iec, 1)

old_conv = '''static void audio_convert_s16_stereo_frames(const uint8_t* src, uint32_t* dst, uint32_t frames) {
    const uint8_t* p = src;
    uint32_t* q = dst;
    uint32_t i;

    for (i = 0; i < frames; i++) {
        int16_t left = (int16_t)((uint16_t)p[0] | ((uint16_t)p[1] << 8));
        int16_t right = (int16_t)((uint16_t)p[2] | ((uint16_t)p[3] << 8));

        q[0] = iec958_subframe((int32_t)left << 16);
        q[1] = iec958_subframe((int32_t)right << 16);
        p += 4;
        q += 2;
    }
}

static void audio_frame_to_mai_words(const uint8_t* frame, uint32_t* words) {
    uint32_t sample_bytes;
    int32_t left;
    int32_t right;

    if (_snd.pcm_cfg.bit_depth == 16) {
        int16_t left16 = (int16_t)((uint16_t)frame[0] | ((uint16_t)frame[1] << 8));
        int16_t right16 = left16;

        if (_snd.pcm_cfg.channels > 1) {
            right16 = (int16_t)((uint16_t)frame[2] | ((uint16_t)frame[3] << 8));
        }
        words[0] = iec958_subframe((int32_t)left16 << 16);
        words[1] = iec958_subframe((int32_t)right16 << 16);
        return;
    }

    sample_bytes = audio_sample_bytes(_snd.pcm_cfg.bit_depth);
    left = audio_pcm_sample_to_s32(frame, sample_bytes);
    if (_snd.pcm_cfg.channels > 1) {
        right = audio_pcm_sample_to_s32(frame + sample_bytes, sample_bytes);
    }
    else {
        right = left;
    }
    words[0] = iec958_subframe(left);
    words[1] = iec958_subframe(right);
}'''

new_conv = '''static void audio_convert_s16_stereo_frames(const uint8_t* src, uint32_t* dst, uint32_t frames) {
    const uint8_t* p = src;
    uint32_t* q = dst;
    uint32_t i;
    uint32_t fidx = _snd.iec958_frame_idx;

    for (i = 0; i < frames; i++) {
        int16_t left = (int16_t)((uint16_t)p[0] | ((uint16_t)p[1] << 8));
        int16_t right = (int16_t)((uint16_t)p[2] | ((uint16_t)p[3] << 8));

        q[0] = iec958_subframe_ex((int32_t)left << 16, fidx, false);
        q[1] = iec958_subframe_ex((int32_t)right << 16, fidx, true);
        fidx++;
        if (fidx >= 192u) fidx = 0u;
        p += 4;
        q += 2;
    }
    _snd.iec958_frame_idx = fidx;
}

static void audio_frame_to_mai_words(const uint8_t* frame, uint32_t* words) {
    uint32_t sample_bytes;
    int32_t left;
    int32_t right;
    uint32_t fidx = _snd.iec958_frame_idx;

    if (_snd.pcm_cfg.bit_depth == 16) {
        int16_t left16 = (int16_t)((uint16_t)frame[0] | ((uint16_t)frame[1] << 8));
        int16_t right16 = _snd.pcm_cfg.channels > 1 ?
                (int16_t)((uint16_t)frame[2] | ((uint16_t)frame[3] << 8)) :
                left16;

        words[0] = iec958_subframe_ex((int32_t)left16 << 16, fidx, false);
        words[1] = iec958_subframe_ex((int32_t)right16 << 16, fidx, true);
        _snd.iec958_frame_idx = (fidx + 1u >= 192u) ? 0u : (fidx + 1u);
        return;
    }

    sample_bytes = audio_sample_bytes(_snd.pcm_cfg.bit_depth);
    left = audio_pcm_sample_to_s32(frame, sample_bytes);
    if (_snd.pcm_cfg.channels > 1) {
        right = audio_pcm_sample_to_s32(frame + sample_bytes, sample_bytes);
    }
    else {
        right = left;
    }
    words[0] = iec958_subframe_ex(left, fidx, false);
    words[1] = iec958_subframe_ex(right, fidx, true);
    _snd.iec958_frame_idx = (fidx + 1u >= 192u) ? 0u : (fidx + 1u);
}'''
assert s.count(old_conv) == 1, "audio_convert_s16_stereo_frames anchor not found"
s = s.replace(old_conv, new_conv, 1)

# 6. Reset iec958_frame_idx on queue reset and initialize channel status in hdmi_mai_program
old_qreset = '    _snd.last_push_usec = 0;\n    _snd.need_rebuffer = true;\n    if (DMA_BUFFER_SLOTS > 0) {\n'
new_qreset = '    _snd.last_push_usec = 0;\n    _snd.need_rebuffer = true;\n    _snd.iec958_frame_idx = 0u;\n    if (DMA_BUFFER_SLOTS > 0) {\n'
assert s.count(old_qreset) == 1, "audio_queue_reset anchor not found"
s = s.replace(old_qreset, new_qreset, 1)

old_prog_end = '    /* Audio infoframe so the sink unmutes and decodes the PCM stream. */\n    hdmi_write_audio_infoframe(channels, cfg->rate, cfg->bit_depth);\n}'
new_prog_end = (
    '    iec958_init_channel_status(cfg->rate, cfg->bit_depth);\n\n'
    '    /* Audio infoframe so the sink unmutes and decodes the PCM stream. */\n'
    '    hdmi_write_audio_infoframe(channels, cfg->rate, cfg->bit_depth);\n'
    '}'
)
assert s.count(old_prog_end) == 1, "hdmi_mai_program end anchor not found"
s = s.replace(old_prog_end, new_prog_end, 1)

# 7. Clear stale MAI error/dlate flags right before re-enabling MAI in audio_start
old_start = '''    /* Re-assert MAI enable (it was set during programming). */
    hdreg_wr(_board->off_mai_ctl, hdreg_rd(_board->off_mai_ctl) | VC4_HD_MAI_CTL_ENABLE);'''
new_start = '''    /* Clear any sticky idle underflow/dlate bits and re-assert MAI enable. */
    hdreg_wr(_board->off_mai_ctl,
            (hdreg_rd(_board->off_mai_ctl) & ~(VC4_HD_MAI_CTL_RESET | VC4_HD_MAI_CTL_FLUSH)) |
            VC4_HD_MAI_CTL_DLATE | VC4_HD_MAI_CTL_ERRORE | VC4_HD_MAI_CTL_ERRORF |
            VC4_HD_MAI_CTL_ENABLE);'''
assert s.count(old_start) == 1, "audio_start anchor not found"
s = s.replace(old_start, new_start, 1)

open(p, "w", encoding="utf-8").write(s)
print("[build-raspix-hdmi-soundd] patched hdmi_soundd.c cleanly")
PY

"${CC}" -O2 -march=armv8-a -fno-builtin -fno-common -fstrict-aliasing \
    -Wno-unused-function -Wno-incompatible-pointer-types \
    -I"${WORK_DIR}" \
    -I"${EWOKOS_SDK}/include" \
    -c "${WORK_DIR}/hdmi_soundd.c" -o "${WORK_DIR}/hdmi_soundd.o"

"${LD}" -Ttext=100 \
    "${WORK_DIR}/hdmi_soundd.o" \
    -o "${OUT_BIN}" \
    -L"${EWOKOS_SDK}/lib" \
    -larch_bcm283x \
    --start-group -lewoksys -lc -lgloss -lopenlibm --end-group

chmod 755 "${OUT_BIN}"
echo "[build-raspix-hdmi-soundd] built ${OUT_BIN} ($(wc -c < "${OUT_BIN}" | tr -d ' ') bytes)"
