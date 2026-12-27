/*
 * Bluetooth Classic A2DP 1.3 Source + AVDTP 1.3 + High-Fidelity SBC Streamer
 *
 * Designed for rock-solid interoperability with Bluetooth speakers & headphones
 * (AirPods, Sony, Bose, JBL, Marshall, Edifier, Xiaomi, Anker, etc.):
 *   - Supports BOTH Initiator (host opens AVDTP) and Acceptor (headset opens
 *     AVDTP on reconnect) roles seamlessly
 *   - Negotiates highest-quality SBC (up to 48 kHz Joint Stereo, Bitpool 53,
 *     357 kbps at 921.6 kbps HCI UART; automatically adapts to 44.1 kHz with
 *     clean 16.16 fixed-point resampling or lower bitpool when required)
 *   - Drift-free microsecond RTP media pacer with strict HCI ACL credit reserve
 *     so concurrent Bluetooth keyboards & mice stay zero-jitter
 *   - Auto-START on audio activity (with anti-pop pre-buffer) and auto-SUSPEND
 *     after 3 s of silence to save headphone battery
 */

#include "btd_a2dp.h"
#include "btd_sbc.h"

#include <stdio.h>
#include <string.h>

#include <ewoksys/kernel_tic.h>
#include <ewoksys/klog.h>

/* ---- AVDTP 1.3 Signal Identifiers & Packet Types ------------------------ */

#define AVDTP_PKT_SINGLE    0x00u
#define AVDTP_PKT_START     0x01u
#define AVDTP_PKT_CONTINUE  0x02u
#define AVDTP_PKT_END       0x03u

#define AVDTP_MSG_COMMAND   0x00u
#define AVDTP_MSG_GEN_REJ   0x01u
#define AVDTP_MSG_ACCEPT    0x02u
#define AVDTP_MSG_REJECT    0x03u

#define AVDTP_SIG_DISCOVER             0x01u
#define AVDTP_SIG_GET_CAPABILITIES     0x02u
#define AVDTP_SIG_SET_CONFIGURATION    0x03u
#define AVDTP_SIG_GET_CONFIGURATION    0x04u
#define AVDTP_SIG_RECONFIGURE          0x05u
#define AVDTP_SIG_OPEN                 0x06u
#define AVDTP_SIG_START                0x07u
#define AVDTP_SIG_CLOSE                0x08u
#define AVDTP_SIG_SUSPEND              0x09u
#define AVDTP_SIG_ABORT                0x0Au
#define AVDTP_SIG_GET_ALL_CAPABILITIES 0x0Cu
#define AVDTP_SIG_DELAYREPORT          0x0Du

#define AVDTP_CAT_MEDIA_TRANSPORT  0x01u
#define AVDTP_CAT_MEDIA_CODEC      0x07u
#define AVDTP_CAT_DELAY_REPORTING  0x0Du

#define AVDTP_MEDIA_TYPE_AUDIO     0x00u
#define AVDTP_TSEP_SRC             0x00u
#define AVDTP_TSEP_SNK             0x01u
#define A2DP_CODEC_SBC             0x00u

#define A2DP_LOCAL_SEID            1u
#define A2DP_MAX_REMOTE_SEPS       8

/* Audio input format from audiod: always 48 kHz stereo S16LE (4 bytes/frame). */
#define A2DP_IN_RATE               48000u
#define A2DP_IN_FRAME_BYTES        4u
#define A2DP_PCM_RING_BYTES        65536u /* power of 2 (~341ms @ 48kHz stereo) */
#define A2DP_PCM_RING_MASK         (A2DP_PCM_RING_BYTES - 1u)
/* Target high-water mark (~115ms @ 48kHz stereo) for audiod backpressure:
 * low enough for crisp video A/V sync, deep enough to absorb jitter cleanly. */
#define A2DP_PCM_HIGH_WATER        22016u
/* Pre-buffer (~38ms @ 48kHz stereo) before sending AVDTP_START so the speaker's
 * jitter buffer fills smoothly without startup clicks. */
#define A2DP_START_PREBUF_BYTES    7168u
/* Auto-suspend stream after 3000ms without incoming PCM from audiod. */
#define A2DP_IDLE_SUSPEND_MS       3000u
#define A2DP_SIG_TIMEOUT_MS        3000u
#define A2DP_PEER_HEADSTART_MS     350u

typedef enum {
    A2DP_ST_IDLE = 0,
    A2DP_ST_WAIT_PEER,       /* short grace window in case speaker initiates AVDTP */
    A2DP_ST_SIG_OPENING,     /* waiting for L2CAP signaling channel OPEN */
    A2DP_ST_DISCOVERING,     /* AVDTP_DISCOVER sent */
    A2DP_ST_GET_CAPS,        /* AVDTP_GET_CAPABILITIES sent */
    A2DP_ST_CONFIGURING,     /* AVDTP_SET_CONFIGURATION sent */
    A2DP_ST_OPENING_SEID,    /* AVDTP_OPEN sent */
    A2DP_ST_MEDIA_OPENING,   /* waiting for L2CAP media channel OPEN */
    A2DP_ST_OPEN,            /* ready & suspended (auto-starts on audio) */
    A2DP_ST_STARTING,        /* AVDTP_START sent */
    A2DP_ST_STREAMING,       /* RTP/SBC actively streaming */
    A2DP_ST_SUSPENDING,      /* AVDTP_SUSPEND sent */
} a2dp_state_t;

typedef struct {
    bool          active;
    a2dp_state_t  state;
    uint16_t      acl_handle;
    uint8_t       addr[6];

    l2cap_chan_t* sig_ch;
    l2cap_chan_t* media_ch;
    uint16_t      media_mtu;

    /* AVDTP signaling transaction tracking */
    uint8_t       tx_label;
    uint8_t       pending_sig;
    uint8_t       pending_label;
    uint64_t      step_deadline_ms;
    uint8_t       retries;
    bool          used_get_all_caps;

    /* Discovered remote Audio Sink SEPs */
    uint8_t       remote_seids[A2DP_MAX_REMOTE_SEPS];
    uint8_t       remote_sep_count;
    uint8_t       probe_idx;
    uint8_t       acp_seid;

    /* Negotiated SBC codec state */
    bool          codec_ready;
    sbc_config_t  sbc_cfg;
    sbc_encoder_t sbc_enc;
    uint8_t       sbc_caps_sent[4];
    uint16_t      sbc_frame_len;
    uint8_t       frames_per_pkt;

    /* RTP header state */
    uint16_t      rtp_seq;
    uint32_t      rtp_ts;
    uint32_t      rtp_ssrc;

    /* Drift-free microsecond media pacer */
    uint64_t      next_tx_us;
    uint64_t      last_pcm_ms;
    uint64_t      last_stream_ms;

    /* 48 kHz -> target rate 16.16 fixed-point resampler (passthrough when 48 kHz) */
    uint32_t      resamp_step_fp;
    uint32_t      resamp_phase_fp;
    int16_t       resamp_cur_l, resamp_cur_r;
    int16_t       resamp_next_l, resamp_next_r;
    bool          resamp_have_cur;
    bool          resamp_have_next;

    /* Incoming 48 kHz stereo S16LE PCM ring buffer (fed by audiod via /dev/bt0 write) */
    uint32_t      pcm_rpos;
    uint32_t      pcm_wpos;
    uint8_t       pcm_ring[A2DP_PCM_RING_BYTES];
} bt_a2dp_t;

static bt_a2dp_t _a2dp;

/* ---- Utility helpers ---------------------------------------------------- */

static inline uint64_t a2dp_now_ms(void) {
    return kernel_tic_ms(0);
}

static inline uint64_t a2dp_now_us(void) {
    uint64_t usec = 0;
    uint32_t sec = 0;
    kernel_tic(&sec, &usec);
    return usec;
}

static inline uint32_t a2dp_pcm_buffered(void) {
    return _a2dp.pcm_wpos - _a2dp.pcm_rpos;
}

static void a2dp_pcm_reset(void) {
    _a2dp.pcm_rpos = 0;
    _a2dp.pcm_wpos = 0;
    _a2dp.resamp_phase_fp = 0;
    _a2dp.resamp_cur_l = _a2dp.resamp_cur_r = 0;
    _a2dp.resamp_next_l = _a2dp.resamp_next_r = 0;
    _a2dp.resamp_have_cur = false;
    _a2dp.resamp_have_next = false;
}

static bool a2dp_pcm_pop_48k(int16_t* out_l, int16_t* out_r) {
    if (a2dp_pcm_buffered() < A2DP_IN_FRAME_BYTES) {
        return false;
    }
    uint32_t pos = _a2dp.pcm_rpos & A2DP_PCM_RING_MASK;
    uint8_t tmp[4];
    for (uint32_t i = 0; i < 4u; i++) {
        tmp[i] = _a2dp.pcm_ring[(pos + i) & A2DP_PCM_RING_MASK];
    }
    _a2dp.pcm_rpos += 4u;
    *out_l = (int16_t)((uint16_t)tmp[0] | ((uint16_t)tmp[1] << 8));
    *out_r = (int16_t)((uint16_t)tmp[2] | ((uint16_t)tmp[3] << 8));
    return true;
}

/* Pull `nframes` stereo/mono frames at the negotiated SBC sample rate.
 * When negotiated rate == 48000 Hz, this is a zero-loss 1:1 direct copy. */
static bool a2dp_pull_sbc_pcm(int16_t* out, uint16_t nframes, uint8_t nch) {
    uint32_t out_rate = sbc_sample_rate_hz(&_a2dp.sbc_cfg);
    if (out_rate == A2DP_IN_RATE) {
        uint32_t need_bytes = (uint32_t)nframes * A2DP_IN_FRAME_BYTES;
        if (a2dp_pcm_buffered() < need_bytes) {
            return false;
        }
        for (uint16_t i = 0; i < nframes; i++) {
            int16_t l = 0, r = 0;
            (void)a2dp_pcm_pop_48k(&l, &r);
            if (nch == 1u) {
                out[i] = (int16_t)(((int32_t)l + (int32_t)r) >> 1);
            } else {
                out[i * 2u]     = l;
                out[i * 2u + 1] = r;
            }
        }
        return true;
    }

    /* Resample 48 kHz -> negotiated rate (e.g. 44.1 kHz).
     * Check we have enough source frames buffered before consuming. */
    uint32_t est_src_frames = (uint32_t)((((uint64_t)nframes * (uint64_t)_a2dp.resamp_step_fp) >> 16) + 2u);
    if (a2dp_pcm_buffered() < est_src_frames * A2DP_IN_FRAME_BYTES) {
        return false;
    }

    if (!_a2dp.resamp_have_cur) {
        if (!a2dp_pcm_pop_48k(&_a2dp.resamp_cur_l, &_a2dp.resamp_cur_r)) return false;
        _a2dp.resamp_have_cur = true;
    }
    if (!_a2dp.resamp_have_next) {
        if (!a2dp_pcm_pop_48k(&_a2dp.resamp_next_l, &_a2dp.resamp_next_r)) return false;
        _a2dp.resamp_have_next = true;
    }

    uint32_t step = _a2dp.resamp_step_fp;
    uint32_t phase = _a2dp.resamp_phase_fp;
    for (uint16_t i = 0; i < nframes; i++) {
        uint32_t frac = phase & 0xFFFFu;
        int16_t l = (int16_t)(_a2dp.resamp_cur_l +
            (int32_t)((((int64_t)(_a2dp.resamp_next_l - _a2dp.resamp_cur_l)) * (int64_t)frac) >> 16));
        int16_t r = (int16_t)(_a2dp.resamp_cur_r +
            (int32_t)((((int64_t)(_a2dp.resamp_next_r - _a2dp.resamp_cur_r)) * (int64_t)frac) >> 16));
        if (nch == 1u) {
            out[i] = (int16_t)(((int32_t)l + (int32_t)r) >> 1);
        } else {
            out[i * 2u]     = l;
            out[i * 2u + 1] = r;
        }
        phase += step;
        uint32_t adv = phase >> 16;
        phase &= 0xFFFFu;
        while (adv > 0) {
            _a2dp.resamp_cur_l = _a2dp.resamp_next_l;
            _a2dp.resamp_cur_r = _a2dp.resamp_next_r;
            if (!a2dp_pcm_pop_48k(&_a2dp.resamp_next_l, &_a2dp.resamp_next_r)) {
                _a2dp.resamp_next_l = _a2dp.resamp_cur_l;
                _a2dp.resamp_next_r = _a2dp.resamp_cur_r;
            }
            adv--;
        }
    }
    _a2dp.resamp_phase_fp = phase;
    return true;
}

bool bt_cod_is_audio_sink(uint32_t cod) {
    /* CoD bits 12..8 = Major Device Class 0x04 (Audio/Video), or
     * Major Service Class bit 21 (Audio = 0x200000) / bit 18 (Rendering = 0x040000). */
    uint32_t major = (cod >> 8) & 0x1Fu;
    if (major == 0x04u) return true;
    if ((cod & 0x200000u) != 0 && (cod & 0x040000u) != 0) return true;
    return false;
}

static bool a2dp_str_contains_ci(const char* hay, const char* needle) {
    if (hay == NULL || needle == NULL || needle[0] == '\0') return false;
    size_t nlen = strlen(needle);
    for (size_t i = 0; hay[i] != '\0'; ++i) {
        size_t j = 0;
        while (j < nlen && hay[i + j] != '\0') {
            unsigned char a = (unsigned char)hay[i + j];
            unsigned char b = (unsigned char)needle[j];
            if (a >= 'A' && a <= 'Z') a = (unsigned char)(a + 32);
            if (b >= 'A' && b <= 'Z') b = (unsigned char)(b + 32);
            if (a != b) break;
            ++j;
        }
        if (j == nlen) return true;
    }
    return false;
}

bool bt_dev_is_audio_sink(const bt_device_t* dev) {
    if (dev == NULL) return false;
    if (bt_cod_is_audio_sink(dev->class_of_device)) return true;
    /* Bond-restored classic audio devices from /etc/bt/bt.json may start with
     * class_of_device == 0 before an inquiry/reconnect updates it. */
    if (dev->class_of_device == 0 && !dev->le && dev->name[0] != '\0') {
        static const char* const kAudioHints[] = {
            "airpods", "beats", "homepod", "bose", "jbl", "marshall",
            "edifier", "soundcore", "sennheiser", "wh-1000", "wf-1000",
            "speaker", "headphone", "headset", "earbud", "buds", "audio"
        };
        for (size_t i = 0; i < sizeof(kAudioHints) / sizeof(kAudioHints[0]); ++i) {
            if (a2dp_str_contains_ci(dev->name, kAudioHints[i])) return true;
        }
    }
    return false;
}

static void a2dp_apply_sbc_config(const sbc_config_t* cfg) {
    _a2dp.sbc_cfg = *cfg;
    sbc_encoder_init(&_a2dp.sbc_enc, &_a2dp.sbc_cfg);
    _a2dp.sbc_frame_len = sbc_frame_length(&_a2dp.sbc_cfg);
    _a2dp.codec_ready = true;

    uint32_t out_rate = sbc_sample_rate_hz(&_a2dp.sbc_cfg);
    _a2dp.resamp_step_fp = (uint32_t)((((uint64_t)A2DP_IN_RATE) << 16) / (out_rate ? out_rate : 48000u));
    if (_a2dp.resamp_step_fp == 0) _a2dp.resamp_step_fp = 1u << 16;

    uint16_t eff_mtu = _a2dp.media_mtu ? _a2dp.media_mtu : 672u;
    if (eff_mtu > 895u) eff_mtu = 895u;
    if (eff_mtu < 256u) eff_mtu = 256u;
    /* 12-byte RTP header + 1-byte SBC media payload header = 13 bytes. */
    uint32_t avail = (eff_mtu > 13u) ? (uint32_t)(eff_mtu - 13u) : 128u;
    uint32_t n = (_a2dp.sbc_frame_len > 0) ? (avail / _a2dp.sbc_frame_len) : 1u;
    if (n < 1u) n = 1u;
    if (n > 6u) n = 6u;
    _a2dp.frames_per_pkt = (uint8_t)n;
}

/* ---- AVDTP Signaling Send Helpers --------------------------------------- */

static uint8_t a2dp_next_label(void) {
    uint8_t lbl = (uint8_t)(_a2dp.tx_label & 0x0Fu);
    _a2dp.tx_label = (uint8_t)((_a2dp.tx_label + 1u) & 0x0Fu);
    return lbl;
}

static int a2dp_send_sig(uint8_t label, uint8_t msg_type, uint8_t sig_id,
                         const uint8_t* body, size_t body_len) {
    if (_a2dp.sig_ch == NULL || _a2dp.sig_ch->state != L2CAP_STATE_OPEN) {
        return -1;
    }
    uint8_t pkt[64];
    if (body_len + 2u > sizeof(pkt)) {
        return -1;
    }
    pkt[0] = (uint8_t)(((label & 0x0Fu) << 4) | (AVDTP_PKT_SINGLE << 2) | (msg_type & 0x03u));
    pkt[1] = (uint8_t)(sig_id & 0x3Fu);
    if (body_len > 0 && body != NULL) {
        memcpy(pkt + 2, body, body_len);
    }
    return l2cap_send_pdu(_a2dp.acl_handle, _a2dp.sig_ch->remote_cid, pkt, (uint16_t)(2u + body_len));
}

static void a2dp_send_cmd(uint8_t sig_id, const uint8_t* body, size_t body_len, a2dp_state_t next_st) {
    uint8_t lbl = a2dp_next_label();
    _a2dp.pending_sig = sig_id;
    _a2dp.pending_label = lbl;
    _a2dp.state = next_st;
    _a2dp.step_deadline_ms = a2dp_now_ms() + A2DP_SIG_TIMEOUT_MS;
    (void)a2dp_send_sig(lbl, AVDTP_MSG_COMMAND, sig_id, body, body_len);
}

static void a2dp_send_discover(void) {
    _a2dp.remote_sep_count = 0;
    _a2dp.probe_idx = 0;
    _a2dp.used_get_all_caps = false;
    a2dp_send_cmd(AVDTP_SIG_DISCOVER, NULL, 0, A2DP_ST_DISCOVERING);
}

static void a2dp_probe_next_sep(void) {
    if (_a2dp.probe_idx >= _a2dp.remote_sep_count) {
        slog("bt a2dp no_sbc_sink_found seps=%u\n", _a2dp.remote_sep_count);
        bt_a2dp_stop(true);
        return;
    }
    uint8_t seid = _a2dp.remote_seids[_a2dp.probe_idx];
    uint8_t body[1] = { (uint8_t)(seid << 2) };
    uint8_t sig = _a2dp.used_get_all_caps ? AVDTP_SIG_GET_ALL_CAPABILITIES : AVDTP_SIG_GET_CAPABILITIES;
    a2dp_send_cmd(sig, body, sizeof(body), A2DP_ST_GET_CAPS);
}

/* Parse SBC capability octet quad [b0, b1, min_bp, max_bp] and pick best config. */
static bool a2dp_select_sbc_from_caps(const uint8_t caps[4], sbc_config_t* out_cfg, uint8_t out_wire[4]) {
    uint8_t b0 = caps[0];
    uint8_t b1 = caps[1];
    uint8_t min_bp = caps[2];
    uint8_t max_bp = caps[3];

    /* Sampling frequency (bits 7..4 of b0: 16k=0x80, 32k=0x40, 44.1k=0x20, 48k=0x10).
     * Prefer 48 kHz (native audiod mix rate -> zero resampling), fallback 44.1 kHz. */
    uint8_t freq_bit, freq_val;
    if (b0 & 0x10u)      { freq_bit = 0x10u; freq_val = SBC_FREQ_48000; }
    else if (b0 & 0x20u) { freq_bit = 0x20u; freq_val = SBC_FREQ_44100; }
    else if (b0 & 0x40u) { freq_bit = 0x40u; freq_val = SBC_FREQ_32000; }
    else if (b0 & 0x80u) { freq_bit = 0x80u; freq_val = SBC_FREQ_16000; }
    else return false;

    /* Channel mode (bits 3..0 of b0: Mono=0x08, Dual=0x04, Stereo=0x02, JointStereo=0x01). */
    uint8_t mode_bit, mode_val;
    if (b0 & 0x01u)      { mode_bit = 0x01u; mode_val = SBC_MODE_JOINT_STEREO; }
    else if (b0 & 0x02u) { mode_bit = 0x02u; mode_val = SBC_MODE_STEREO; }
    else if (b0 & 0x04u) { mode_bit = 0x04u; mode_val = SBC_MODE_DUAL_CHANNEL; }
    else if (b0 & 0x08u) { mode_bit = 0x08u; mode_val = SBC_MODE_MONO; }
    else return false;

    /* Block length (bits 7..4 of b1: 4=0x80, 8=0x40, 12=0x20, 16=0x10). */
    uint8_t blk_bit, blk_val;
    if (b1 & 0x10u)      { blk_bit = 0x10u; blk_val = SBC_BLOCKS_16; }
    else if (b1 & 0x20u) { blk_bit = 0x20u; blk_val = SBC_BLOCKS_12; }
    else if (b1 & 0x40u) { blk_bit = 0x40u; blk_val = SBC_BLOCKS_8; }
    else if (b1 & 0x80u) { blk_bit = 0x80u; blk_val = SBC_BLOCKS_4; }
    else return false;

    /* Subbands (bits 3..2 of b1: 4=0x08, 8=0x04). */
    uint8_t sb_bit, sb_val;
    if (b1 & 0x04u)      { sb_bit = 0x04u; sb_val = SBC_SUBBANDS_8; }
    else if (b1 & 0x08u) { sb_bit = 0x08u; sb_val = SBC_SUBBANDS_4; }
    else return false;

    /* Allocation method (bits 1..0 of b1: SNR=0x02, Loudness=0x01). */
    uint8_t alloc_bit, alloc_val;
    if (b1 & 0x01u)      { alloc_bit = 0x01u; alloc_val = SBC_ALLOC_LOUDNESS; }
    else if (b1 & 0x02u) { alloc_bit = 0x02u; alloc_val = SBC_ALLOC_SNR; }
    else return false;

    /* High-fidelity bitpool selection:
     * At >= 460800 bps HCI UART: full Bluetooth SIG High Quality bitpool 53 (~328-357 kbps).
     * At 115200 bps fallback UART: cap to bitpool 14 (~96 kbps) so audio stays stutter-free. */
    uint8_t target_bp = (_bt_uart_baud >= 460800u) ? 53u : 14u;
    if (min_bp < 2u) min_bp = 2u;
    if (max_bp < min_bp) max_bp = min_bp;
    if (max_bp > 53u) max_bp = 53u;
    uint8_t chosen_bp = target_bp;
    if (chosen_bp > max_bp) chosen_bp = max_bp;
    if (chosen_bp < min_bp) chosen_bp = min_bp;

    out_cfg->freq     = freq_val;
    out_cfg->blocks   = blk_val;
    out_cfg->mode     = mode_val;
    out_cfg->alloc    = alloc_val;
    out_cfg->subbands = sb_val;
    out_cfg->bitpool  = chosen_bp;

    out_wire[0] = (uint8_t)(freq_bit | mode_bit);
    out_wire[1] = (uint8_t)(blk_bit | sb_bit | alloc_bit);
    out_wire[2] = min_bp;
    out_wire[3] = chosen_bp;
    return true;
}

static bool a2dp_decode_wire_sbc(const uint8_t wire[4], sbc_config_t* out_cfg) {
    uint8_t dummy[4];
    return a2dp_select_sbc_from_caps(wire, out_cfg, dummy);
}

/* ---- AVDTP Acceptor (Inbound Commands from Speaker/Headphone) ----------- */

static void a2dp_handle_inbound_cmd(uint8_t label, uint8_t sig_id,
                                    const uint8_t* body, size_t body_len) {
    switch (sig_id) {
    case AVDTP_SIG_DISCOVER: {
        /* Advertise 1 Audio Source SEP: SEID=1, in_use=0, media_type=Audio(0), TSEP=SRC(0). */
        uint8_t rsp[2];
        rsp[0] = (uint8_t)((A2DP_LOCAL_SEID << 2) | 0x00u);
        rsp[1] = (uint8_t)((AVDTP_MEDIA_TYPE_AUDIO << 4) | (AVDTP_TSEP_SRC << 3));
        (void)a2dp_send_sig(label, AVDTP_MSG_ACCEPT, sig_id, rsp, sizeof(rsp));
        break;
    }
    case AVDTP_SIG_GET_CAPABILITIES:
    case AVDTP_SIG_GET_ALL_CAPABILITIES: {
        /* Media Transport + SBC Codec (44.1/48 kHz, all modes, 16/12/8/4 blocks,
         * 8/4 subbands, Loudness/SNR, bitpool 2..53). */
        uint8_t max_bp = (_bt_uart_baud >= 460800u) ? 53u : 14u;
        uint8_t rsp[10] = {
            AVDTP_CAT_MEDIA_TRANSPORT, 0x00u,
            AVDTP_CAT_MEDIA_CODEC, 0x06u,
            (uint8_t)(AVDTP_MEDIA_TYPE_AUDIO << 4), A2DP_CODEC_SBC,
            0x3Fu, /* 44.1k | 48k | Mono | Dual | Stereo | JointStereo */
            0xFFu, /* 4/8/12/16 blocks | 4/8 subbands | SNR/Loudness */
            2u, max_bp
        };
        (void)a2dp_send_sig(label, AVDTP_MSG_ACCEPT, sig_id, rsp, sizeof(rsp));
        break;
    }
    case AVDTP_SIG_SET_CONFIGURATION: {
        if (body_len < 2u) {
            uint8_t err[2] = { 0x00u, 0x11u };
            (void)a2dp_send_sig(label, AVDTP_MSG_REJECT, sig_id, err, sizeof(err));
            return;
        }
        uint8_t int_seid = (uint8_t)(body[1] >> 2);
        size_t pos = 2u;
        bool parsed_sbc = false;
        while (pos + 2u <= body_len) {
            uint8_t cat = body[pos];
            uint8_t clen = body[pos + 1u];
            if (pos + 2u + clen > body_len) break;
            if (cat == AVDTP_CAT_MEDIA_CODEC && clen >= 6u && body[pos + 3u] == A2DP_CODEC_SBC) {
                sbc_config_t cfg;
                if (a2dp_decode_wire_sbc(body + pos + 4u, &cfg)) {
                    memcpy(_a2dp.sbc_caps_sent, body + pos + 4u, 4u);
                    a2dp_apply_sbc_config(&cfg);
                    parsed_sbc = true;
                }
            }
            pos += 2u + clen;
        }
        if (!parsed_sbc) {
            uint8_t err[2] = { AVDTP_CAT_MEDIA_CODEC, 0xC1u };
            (void)a2dp_send_sig(label, AVDTP_MSG_REJECT, sig_id, err, sizeof(err));
            return;
        }
        _a2dp.acp_seid = int_seid;
        _a2dp.pending_sig = 0;
        (void)a2dp_send_sig(label, AVDTP_MSG_ACCEPT, sig_id, NULL, 0);
        slog("bt a2dp peer_configured seid=%u rate=%u bp=%u kbps=%u\n",
             _a2dp.acp_seid, sbc_sample_rate_hz(&_a2dp.sbc_cfg),
             _a2dp.sbc_cfg.bitpool, sbc_bitrate_kbps(&_a2dp.sbc_cfg));
        break;
    }
    case AVDTP_SIG_OPEN: {
        (void)a2dp_send_sig(label, AVDTP_MSG_ACCEPT, sig_id, NULL, 0);
        _a2dp.state = A2DP_ST_MEDIA_OPENING;
        _a2dp.step_deadline_ms = a2dp_now_ms() + A2DP_SIG_TIMEOUT_MS;
        break;
    }
    case AVDTP_SIG_START: {
        (void)a2dp_send_sig(label, AVDTP_MSG_ACCEPT, sig_id, NULL, 0);
        if (_a2dp.media_ch != NULL && _a2dp.media_ch->state == L2CAP_STATE_OPEN) {
            _a2dp.state = A2DP_ST_STREAMING;
            _a2dp.next_tx_us = a2dp_now_us();
            _a2dp.last_stream_ms = a2dp_now_ms();
        }
        break;
    }
    case AVDTP_SIG_SUSPEND: {
        (void)a2dp_send_sig(label, AVDTP_MSG_ACCEPT, sig_id, NULL, 0);
        if (_a2dp.state == A2DP_ST_STREAMING || _a2dp.state == A2DP_ST_STARTING) {
            _a2dp.state = A2DP_ST_OPEN;
        }
        break;
    }
    case AVDTP_SIG_CLOSE:
    case AVDTP_SIG_ABORT: {
        (void)a2dp_send_sig(label, AVDTP_MSG_ACCEPT, sig_id, NULL, 0);
        bt_a2dp_stop(true);
        break;
    }
    case AVDTP_SIG_DELAYREPORT: {
        (void)a2dp_send_sig(label, AVDTP_MSG_ACCEPT, sig_id, NULL, 0);
        break;
    }
    default: {
        (void)a2dp_send_sig(label, AVDTP_MSG_GEN_REJ, sig_id, NULL, 0);
        break;
    }
    }
}

/* ---- AVDTP Initiator (Responses from Speaker/Headphone) ----------------- */

static void a2dp_handle_response(uint8_t label, uint8_t msg_type, uint8_t sig_id,
                                 const uint8_t* body, size_t body_len) {
    (void)label;

    if (msg_type != AVDTP_MSG_ACCEPT) {
        uint8_t err_code = (body_len > 0) ? body[body_len - 1u] : 0xffu;
        slog("bt a2dp sig_reject sig=0x%02x err=0x%02x state=%d\n",
             sig_id, err_code, (int)_a2dp.state);
        if (sig_id == AVDTP_SIG_GET_CAPABILITIES && !_a2dp.used_get_all_caps) {
            _a2dp.used_get_all_caps = true;
            a2dp_probe_next_sep();
            return;
        }
        if (sig_id == AVDTP_SIG_GET_CAPABILITIES || sig_id == AVDTP_SIG_GET_ALL_CAPABILITIES) {
            _a2dp.used_get_all_caps = false;
            _a2dp.probe_idx++;
            a2dp_probe_next_sep();
            return;
        }
        if (sig_id == AVDTP_SIG_START) {
            _a2dp.state = A2DP_ST_OPEN;
            return;
        }
        if (sig_id == AVDTP_SIG_SUSPEND) {
            _a2dp.state = A2DP_ST_OPEN;
            return;
        }
        return;
    }

    _a2dp.pending_sig = 0;
    _a2dp.retries = 0;

    switch (sig_id) {
    case AVDTP_SIG_DISCOVER: {
        _a2dp.remote_sep_count = 0;
        for (size_t i = 0; i + 1u < body_len && _a2dp.remote_sep_count < A2DP_MAX_REMOTE_SEPS; i += 2u) {
            uint8_t seid = (uint8_t)(body[i] >> 2);
            bool in_use  = ((body[i] >> 1) & 1u) != 0;
            uint8_t media = (uint8_t)(body[i + 1u] >> 4);
            uint8_t tsep  = (uint8_t)((body[i + 1u] >> 3) & 1u);
            if (seid != 0 && !in_use && media == AVDTP_MEDIA_TYPE_AUDIO && tsep == AVDTP_TSEP_SNK) {
                _a2dp.remote_seids[_a2dp.remote_sep_count++] = seid;
            }
        }
        slog("bt a2dp discovered audio_sinks=%u\n", _a2dp.remote_sep_count);
        _a2dp.probe_idx = 0;
        a2dp_probe_next_sep();
        break;
    }

    case AVDTP_SIG_GET_CAPABILITIES:
    case AVDTP_SIG_GET_ALL_CAPABILITIES: {
        bool found_sbc = false;
        sbc_config_t cfg;
        uint8_t wire[4];
        size_t pos = 0;
        while (pos + 2u <= body_len) {
            uint8_t cat = body[pos];
            uint8_t clen = body[pos + 1u];
            if (pos + 2u + clen > body_len) break;
            if (cat == AVDTP_CAT_MEDIA_CODEC && clen >= 6u &&
                ((body[pos + 2u] >> 4) == AVDTP_MEDIA_TYPE_AUDIO) &&
                body[pos + 3u] == A2DP_CODEC_SBC) {
                if (a2dp_select_sbc_from_caps(body + pos + 4u, &cfg, wire)) {
                    found_sbc = true;
                    break;
                }
            }
            pos += 2u + clen;
        }
        if (!found_sbc) {
            _a2dp.used_get_all_caps = false;
            _a2dp.probe_idx++;
            a2dp_probe_next_sep();
            return;
        }
        _a2dp.acp_seid = _a2dp.remote_seids[_a2dp.probe_idx];
        memcpy(_a2dp.sbc_caps_sent, wire, 4u);
        a2dp_apply_sbc_config(&cfg);

        uint8_t set_cfg[12] = {
            (uint8_t)(_a2dp.acp_seid << 2),
            (uint8_t)(A2DP_LOCAL_SEID << 2),
            AVDTP_CAT_MEDIA_TRANSPORT, 0x00u,
            AVDTP_CAT_MEDIA_CODEC, 0x06u,
            (uint8_t)(AVDTP_MEDIA_TYPE_AUDIO << 4), A2DP_CODEC_SBC,
            wire[0], wire[1], wire[2], wire[3]
        };
        slog("bt a2dp set_cfg seid=%u rate=%u mode=%u bp=%u kbps=%u\n",
             _a2dp.acp_seid, sbc_sample_rate_hz(&cfg), cfg.mode,
             cfg.bitpool, sbc_bitrate_kbps(&cfg));
        a2dp_send_cmd(AVDTP_SIG_SET_CONFIGURATION, set_cfg, sizeof(set_cfg), A2DP_ST_CONFIGURING);
        break;
    }

    case AVDTP_SIG_SET_CONFIGURATION: {
        uint8_t open_body[1] = { (uint8_t)(_a2dp.acp_seid << 2) };
        a2dp_send_cmd(AVDTP_SIG_OPEN, open_body, sizeof(open_body), A2DP_ST_OPENING_SEID);
        break;
    }

    case AVDTP_SIG_OPEN: {
        _a2dp.state = A2DP_ST_MEDIA_OPENING;
        _a2dp.step_deadline_ms = a2dp_now_ms() + A2DP_SIG_TIMEOUT_MS;
        if (_a2dp.media_ch == NULL) {
            _a2dp.media_ch = l2cap_chan_open_new(_a2dp.acl_handle, L2CAP_PSM_AVDTP);
        }
        break;
    }

    case AVDTP_SIG_START: {
        _a2dp.state = A2DP_ST_STREAMING;
        _a2dp.next_tx_us = a2dp_now_us();
        _a2dp.last_stream_ms = a2dp_now_ms();
        slog("bt a2dp streaming_started mtu=%u fpp=%u flen=%u kbps=%u\n",
             _a2dp.media_mtu, _a2dp.frames_per_pkt, _a2dp.sbc_frame_len,
             sbc_bitrate_kbps(&_a2dp.sbc_cfg));
        break;
    }

    case AVDTP_SIG_SUSPEND: {
        _a2dp.state = A2DP_ST_OPEN;
        slog("bt a2dp suspended\n");
        break;
    }

    default:
        break;
    }
}

/* ---- Public Lifecycle & L2CAP Hooks ------------------------------------- */

void bt_a2dp_init(void) {
    memset(&_a2dp, 0, sizeof(_a2dp));
    _a2dp.rtp_ssrc = 0x45574F4Bu; /* "EWOK" */
}

void bt_a2dp_start(uint16_t handle, const uint8_t* addr, bool defer_for_peer) {
    if (handle == 0 || addr == NULL) return;
    if (_a2dp.active && _a2dp.acl_handle == handle && _a2dp.state >= A2DP_ST_SIG_OPENING) {
        return;
    }
    if (_a2dp.active && _a2dp.acl_handle != handle) {
        bt_a2dp_stop(true);
    }
    memset(&_a2dp, 0, sizeof(_a2dp));
    _a2dp.active = true;
    _a2dp.acl_handle = handle;
    memcpy(_a2dp.addr, addr, 6u);
    _a2dp.media_mtu = 672u;
    _a2dp.rtp_ssrc = 0x45574F4Bu;
    a2dp_pcm_reset();

    char astr[24];
    bt_addr_to_str(addr, astr, sizeof(astr));
    slog("bt a2dp start %s handle=0x%04x defer=%d\n", astr, handle, defer_for_peer ? 1 : 0);

    if (defer_for_peer) {
        _a2dp.state = A2DP_ST_WAIT_PEER;
        _a2dp.step_deadline_ms = a2dp_now_ms() + A2DP_PEER_HEADSTART_MS;
    } else {
        _a2dp.state = A2DP_ST_SIG_OPENING;
        _a2dp.step_deadline_ms = a2dp_now_ms() + A2DP_SIG_TIMEOUT_MS;
        _a2dp.sig_ch = l2cap_chan_open_new(handle, L2CAP_PSM_AVDTP);
    }
}

void bt_a2dp_stop(bool close_channels) {
    if (!_a2dp.active) return;
    char astr[24];
    bt_addr_to_str(_a2dp.addr, astr, sizeof(astr));
    slog("bt a2dp stop %s state=%d\n", astr, (int)_a2dp.state);

    l2cap_chan_t* m = _a2dp.media_ch;
    l2cap_chan_t* s = _a2dp.sig_ch;
    _a2dp.media_ch = NULL;
    _a2dp.sig_ch = NULL;
    _a2dp.active = false;
    _a2dp.state = A2DP_ST_IDLE;
    _a2dp.codec_ready = false;
    a2dp_pcm_reset();

    if (close_channels) {
        if (m != NULL) l2cap_chan_close(m, true);
        if (s != NULL) l2cap_chan_close(s, true);
    }
    bt_emit("a2dp_close %s\n", astr);
}

void bt_a2dp_link_closed(uint16_t handle) {
    if (_a2dp.active && _a2dp.acl_handle == handle) {
        bt_a2dp_stop(false);
    }
}

bool bt_a2dp_can_accept_channel(uint16_t handle) {
    if (!_a2dp.active) return true;
    if (_a2dp.acl_handle != handle) return false;
    return (_a2dp.sig_ch == NULL || _a2dp.media_ch == NULL);
}

void bt_a2dp_accept_channel(l2cap_chan_t* ch) {
    if (ch == NULL) return;
    if (!_a2dp.active) {
        bt_device_t* dev = bt_find_device_by_handle(ch->acl_handle);
        memset(&_a2dp, 0, sizeof(_a2dp));
        _a2dp.active = true;
        _a2dp.acl_handle = ch->acl_handle;
        if (dev != NULL) memcpy(_a2dp.addr, dev->addr, 6u);
        _a2dp.media_mtu = 672u;
        _a2dp.rtp_ssrc = 0x45574F4Bu;
        a2dp_pcm_reset();
    }
    if (_a2dp.sig_ch == NULL) {
        _a2dp.sig_ch = ch;
        _a2dp.state = A2DP_ST_SIG_OPENING;
        _a2dp.step_deadline_ms = a2dp_now_ms() + A2DP_SIG_TIMEOUT_MS;
        slog("bt a2dp accept_sig handle=0x%04x lcid=0x%04x\n", ch->acl_handle, ch->local_cid);
    } else if (_a2dp.media_ch == NULL) {
        _a2dp.media_ch = ch;
        _a2dp.state = A2DP_ST_MEDIA_OPENING;
        _a2dp.step_deadline_ms = a2dp_now_ms() + A2DP_SIG_TIMEOUT_MS;
        slog("bt a2dp accept_media handle=0x%04x lcid=0x%04x\n", ch->acl_handle, ch->local_cid);
    }
}

void bt_a2dp_channel_closed(l2cap_chan_t* ch) {
    if (!_a2dp.active || ch == NULL) return;
    if (_a2dp.media_ch == ch) {
        _a2dp.media_ch = NULL;
        if (_a2dp.state >= A2DP_ST_MEDIA_OPENING) {
            _a2dp.state = A2DP_ST_IDLE;
            bt_a2dp_stop(true);
        }
    } else if (_a2dp.sig_ch == ch) {
        _a2dp.sig_ch = NULL;
        bt_a2dp_stop(true);
    }
}

void bt_a2dp_on_data(l2cap_chan_t* ch, const uint8_t* payload, size_t len) {
    if (!_a2dp.active || ch != _a2dp.sig_ch || len < 2u) {
        return;
    }
    uint8_t label    = (uint8_t)((payload[0] >> 4) & 0x0Fu);
    uint8_t pkt_type = (uint8_t)((payload[0] >> 2) & 0x03u);
    uint8_t msg_type = (uint8_t)(payload[0] & 0x03u);
    uint8_t sig_id   = (uint8_t)(payload[1] & 0x3Fu);

    if (pkt_type != AVDTP_PKT_SINGLE) {
        /* Multi-packet AVDTP signaling is rare for SBC; ignore non-single fragments safely. */
        return;
    }
    if (msg_type == AVDTP_MSG_COMMAND) {
        a2dp_handle_inbound_cmd(label, sig_id, payload + 2u, len - 2u);
    } else {
        a2dp_handle_response(label, msg_type, sig_id, payload + 2u, len - 2u);
    }
}

/* ---- Media Streaming Pacer & State Machine Step ------------------------- */

static void a2dp_pump_media(void) {
    if (_a2dp.state != A2DP_ST_STREAMING || !_a2dp.codec_ready ||
        _a2dp.media_ch == NULL || _a2dp.media_ch->state != L2CAP_STATE_OPEN) {
        return;
    }

    uint64_t now_us = a2dp_now_us();
    uint64_t now_ms = a2dp_now_ms();

    /* Auto-suspend after 3s of silence so headphones save battery & radio stays quiet. */
    if (_a2dp.last_pcm_ms != 0 && (now_ms - _a2dp.last_pcm_ms) >= A2DP_IDLE_SUSPEND_MS &&
        a2dp_pcm_buffered() < A2DP_IN_FRAME_BYTES * 128u) {
        uint8_t body[1] = { (uint8_t)(_a2dp.acp_seid << 2) };
        a2dp_send_cmd(AVDTP_SIG_SUSPEND, body, sizeof(body), A2DP_ST_SUSPENDING);
        return;
    }

    if (now_us < _a2dp.next_tx_us) {
        return;
    }

    /* Always reserve 2 ACL credits for concurrent Bluetooth keyboards, mice & signaling. */
    if (_acl_credits <= 2u) {
        return;
    }

    uint8_t nch = sbc_num_channels(&_a2dp.sbc_cfg);
    uint16_t spf = sbc_pcm_frames_per_frame(&_a2dp.sbc_cfg);
    uint32_t out_rate = sbc_sample_rate_hz(&_a2dp.sbc_cfg);
    uint8_t fpp = _a2dp.frames_per_pkt ? _a2dp.frames_per_pkt : 1u;

    /* Encode up to 2 RTP packets per loop_step if catching up, never bursting. */
    for (int burst = 0; burst < 2; burst++) {
        if (now_us < _a2dp.next_tx_us || _acl_credits <= 2u) {
            break;
        }

        uint8_t rtp[1024];
        /* 12-byte RTP header (RFC 3550 / A2DP Spec §4.3.4):
         * V=2, P=0, X=0, CC=0 -> 0x80; M=0, PT=96 (0x60) */
        rtp[0]  = 0x80u;
        rtp[1]  = 0x60u;
        rtp[2]  = (uint8_t)(_a2dp.rtp_seq >> 8);
        rtp[3]  = (uint8_t)(_a2dp.rtp_seq & 0xFFu);
        rtp[4]  = (uint8_t)(_a2dp.rtp_ts >> 24);
        rtp[5]  = (uint8_t)((_a2dp.rtp_ts >> 16) & 0xFFu);
        rtp[6]  = (uint8_t)((_a2dp.rtp_ts >> 8) & 0xFFu);
        rtp[7]  = (uint8_t)(_a2dp.rtp_ts & 0xFFu);
        rtp[8]  = (uint8_t)(_a2dp.rtp_ssrc >> 24);
        rtp[9]  = (uint8_t)((_a2dp.rtp_ssrc >> 16) & 0xFFu);
        rtp[10] = (uint8_t)((_a2dp.rtp_ssrc >> 8) & 0xFFu);
        rtp[11] = (uint8_t)(_a2dp.rtp_ssrc & 0xFFu);

        /* 1-byte SBC Media Payload Header (F=0, S=0, L=0, num_frames=fpp) */
        size_t pos = 13u;
        uint8_t encoded_cnt = 0;
        int16_t pcm_tmp[SBC_MAX_PCM_FRAMES * 2u];

        for (uint8_t f = 0; f < fpp; f++) {
            if (!a2dp_pull_sbc_pcm(pcm_tmp, spf, nch)) {
                break;
            }
            size_t flen = sbc_encode_frame(&_a2dp.sbc_enc, pcm_tmp, rtp + pos, sizeof(rtp) - pos);
            if (flen == 0) break;
            pos += flen;
            encoded_cnt++;
        }

        if (encoded_cnt == 0) {
            /* No PCM buffered right now — slip deadline gently so we don't spin. */
            _a2dp.next_tx_us = now_us + 4000ull;
            break;
        }

        rtp[12] = (uint8_t)(encoded_cnt & 0x0Fu);
        if (l2cap_send_pdu(_a2dp.acl_handle, _a2dp.media_ch->remote_cid, rtp, (uint16_t)pos) != 0) {
            _a2dp.next_tx_us = now_us + 5000ull;
            break;
        }

        _a2dp.rtp_seq++;
        uint32_t samples_sent = (uint32_t)encoded_cnt * (uint32_t)spf;
        _a2dp.rtp_ts += samples_sent;
        _a2dp.last_stream_ms = now_ms;

        /* Drift-free deadline step; clamp only if OS paused > 80ms to avoid burst flood. */
        uint64_t dur_us = ((uint64_t)samples_sent * 1000000ull) / (out_rate ? out_rate : 48000ull);
        _a2dp.next_tx_us += dur_us;
        if (now_us > _a2dp.next_tx_us + 80000ull) {
            _a2dp.next_tx_us = now_us + dur_us;
        }
        now_us = a2dp_now_us();
    }
}

void bt_a2dp_step(void) {
    if (!_a2dp.active) return;

    uint64_t now = a2dp_now_ms();

    switch (_a2dp.state) {
    case A2DP_ST_WAIT_PEER:
        if (now >= _a2dp.step_deadline_ms) {
            _a2dp.state = A2DP_ST_SIG_OPENING;
            _a2dp.step_deadline_ms = now + A2DP_SIG_TIMEOUT_MS;
            if (_a2dp.sig_ch == NULL) {
                _a2dp.sig_ch = l2cap_chan_open_new(_a2dp.acl_handle, L2CAP_PSM_AVDTP);
            }
        }
        break;

    case A2DP_ST_SIG_OPENING:
        if (_a2dp.sig_ch != NULL && _a2dp.sig_ch->state == L2CAP_STATE_OPEN) {
            /* If we initiated the signaling channel, kick off AVDTP_DISCOVER right away.
             * If the speaker initiated it, give the speaker ~600ms to send DISCOVER;
             * if it stays quiet, take initiative ourselves! */
            if (!_a2dp.sig_ch->incoming || now >= _a2dp.step_deadline_ms) {
                a2dp_send_discover();
            } else if (_a2dp.step_deadline_ms > now + 650u) {
                _a2dp.step_deadline_ms = now + 600u;
            }
        } else if (now >= _a2dp.step_deadline_ms) {
            slog("bt a2dp sig_open_timeout\n");
            bt_a2dp_stop(true);
        }
        break;

    case A2DP_ST_MEDIA_OPENING:
        if (_a2dp.media_ch != NULL && _a2dp.media_ch->state == L2CAP_STATE_OPEN) {
            uint16_t rmtu = l2cap_chan_remote_mtu(_a2dp.media_ch);
            _a2dp.media_mtu = (rmtu >= 256u) ? rmtu : 672u;
            if (_a2dp.codec_ready) {
                a2dp_apply_sbc_config(&_a2dp.sbc_cfg);
            }
            _a2dp.state = A2DP_ST_OPEN;
            char astr[24];
            bt_addr_to_str(_a2dp.addr, astr, sizeof(astr));
            bt_emit("a2dp_ready %s rate=%u bp=%u kbps=%u mtu=%u\n",
                    astr, sbc_sample_rate_hz(&_a2dp.sbc_cfg),
                    _a2dp.sbc_cfg.bitpool, sbc_bitrate_kbps(&_a2dp.sbc_cfg),
                    _a2dp.media_mtu);
            slog("bt a2dp ready %s rate=%u bp=%u kbps=%u mtu=%u fpp=%u\n",
                 astr, sbc_sample_rate_hz(&_a2dp.sbc_cfg),
                 _a2dp.sbc_cfg.bitpool, sbc_bitrate_kbps(&_a2dp.sbc_cfg),
                 _a2dp.media_mtu, _a2dp.frames_per_pkt);
        } else if (now >= _a2dp.step_deadline_ms) {
            slog("bt a2dp media_open_timeout\n");
            bt_a2dp_stop(true);
        }
        break;

    case A2DP_ST_OPEN:
        /* Auto-START once audiod has pre-buffered >= 38ms of audio PCM. */
        if (a2dp_pcm_buffered() >= A2DP_START_PREBUF_BYTES) {
            uint8_t body[1] = { (uint8_t)(_a2dp.acp_seid << 2) };
            a2dp_send_cmd(AVDTP_SIG_START, body, sizeof(body), A2DP_ST_STARTING);
        }
        break;

    case A2DP_ST_STREAMING:
        a2dp_pump_media();
        break;

    case A2DP_ST_DISCOVERING:
    case A2DP_ST_GET_CAPS:
    case A2DP_ST_CONFIGURING:
    case A2DP_ST_OPENING_SEID:
    case A2DP_ST_STARTING:
    case A2DP_ST_SUSPENDING:
        if (now >= _a2dp.step_deadline_ms) {
            slog("bt a2dp sig_timeout state=%d sig=0x%02x retries=%u\n",
                 (int)_a2dp.state, _a2dp.pending_sig, _a2dp.retries);
            if (_a2dp.state == A2DP_ST_STARTING || _a2dp.state == A2DP_ST_SUSPENDING) {
                _a2dp.state = A2DP_ST_OPEN;
            } else if (++_a2dp.retries <= 2u && _a2dp.state == A2DP_ST_DISCOVERING) {
                a2dp_send_discover();
            } else {
                bt_a2dp_stop(true);
            }
        }
        break;

    default:
        break;
    }
}

bool bt_a2dp_is_streaming(void) {
    return _a2dp.active && _a2dp.state == A2DP_ST_STREAMING;
}

bool bt_a2dp_is_active(void) {
    return _a2dp.active && _a2dp.state >= A2DP_ST_OPEN && _a2dp.codec_ready;
}

bool bt_a2dp_owns_handle(uint16_t handle) {
    return _a2dp.active && _a2dp.acl_handle == handle;
}

int bt_a2dp_write_pcm(const void* buf, int size) {
    if (buf == NULL || size <= 0) return 0;
    if (!bt_a2dp_is_active()) return -1;

    uint32_t buffered = a2dp_pcm_buffered();
    if (buffered >= A2DP_PCM_HIGH_WATER) {
        return 0; /* backpressure to audiod */
    }
    uint32_t room = A2DP_PCM_HIGH_WATER - buffered;
    uint32_t req = (uint32_t)size;
    if (req > room) req = room;
    req = (req / A2DP_IN_FRAME_BYTES) * A2DP_IN_FRAME_BYTES;
    if (req == 0) return 0;

    const uint8_t* src = (const uint8_t*)buf;
    uint32_t pos = _a2dp.pcm_wpos & A2DP_PCM_RING_MASK;
    uint32_t first = A2DP_PCM_RING_BYTES - pos;
    if (first >= req) {
        memcpy(_a2dp.pcm_ring + pos, src, req);
    } else {
        memcpy(_a2dp.pcm_ring + pos, src, first);
        memcpy(_a2dp.pcm_ring, src + first, req - first);
    }
    _a2dp.pcm_wpos += req;
    _a2dp.last_pcm_ms = a2dp_now_ms();
    return (int)req;
}

void bt_a2dp_format_state(char* out, size_t out_sz) {
    if (out == NULL || out_sz == 0) return;
    if (!bt_a2dp_is_active()) {
        snprintf(out, out_sz, "a2dp active=0 streaming=0\n");
        return;
    }
    char astr[24];
    bt_addr_to_str(_a2dp.addr, astr, sizeof(astr));
    bt_device_t* dev = bt_find_device(_a2dp.addr, false);
    const char* name = (dev != NULL && dev->name[0] != 0) ? dev->name : astr;
    const char* mode =
        (_a2dp.sbc_cfg.mode == SBC_MODE_JOINT_STEREO) ? "joint_stereo" :
        (_a2dp.sbc_cfg.mode == SBC_MODE_STEREO)       ? "stereo" :
        (_a2dp.sbc_cfg.mode == SBC_MODE_DUAL_CHANNEL) ? "dual" : "mono";
    uint32_t buf_ms = (a2dp_pcm_buffered() * 1000u) / (A2DP_IN_RATE * A2DP_IN_FRAME_BYTES);
    snprintf(out, out_sz,
             "a2dp active=1 streaming=%d addr=%s rate=%u mode=%s bitpool=%u kbps=%u mtu=%u buf_ms=%u baud=%u name=%s\n",
             _a2dp.state == A2DP_ST_STREAMING ? 1 : 0,
             astr,
             sbc_sample_rate_hz(&_a2dp.sbc_cfg),
             mode,
             _a2dp.sbc_cfg.bitpool,
             sbc_bitrate_kbps(&_a2dp.sbc_cfg),
             _a2dp.media_mtu,
             buf_ms,
             _bt_uart_baud,
             name);
}
