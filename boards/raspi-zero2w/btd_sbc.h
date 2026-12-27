#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Bluetooth SIG A2DP v1.3.2 Appendix B — Subband Codec (SBC) Encoder */

#define SBC_SYNCWORD 0x9Cu

#define SBC_FREQ_16000 0u
#define SBC_FREQ_32000 1u
#define SBC_FREQ_44100 2u
#define SBC_FREQ_48000 3u

#define SBC_BLOCKS_4   0u
#define SBC_BLOCKS_8   1u
#define SBC_BLOCKS_12  2u
#define SBC_BLOCKS_16  3u

#define SBC_MODE_MONO         0u
#define SBC_MODE_DUAL_CHANNEL 1u
#define SBC_MODE_STEREO       2u
#define SBC_MODE_JOINT_STEREO 3u

#define SBC_ALLOC_LOUDNESS 0u
#define SBC_ALLOC_SNR      1u

#define SBC_SUBBANDS_4 0u
#define SBC_SUBBANDS_8 1u

#define SBC_MAX_BLOCKS   16u
#define SBC_MAX_SUBBANDS 8u
#define SBC_MAX_CHANNELS 2u
#define SBC_MAX_PCM_FRAMES (SBC_MAX_BLOCKS * SBC_MAX_SUBBANDS) /* 128 */
#define SBC_MAX_FRAME_BYTES 512u

typedef struct {
    uint8_t freq;       /* SBC_FREQ_* */
    uint8_t blocks;     /* SBC_BLOCKS_* */
    uint8_t mode;       /* SBC_MODE_* */
    uint8_t alloc;      /* SBC_ALLOC_* */
    uint8_t subbands;   /* SBC_SUBBANDS_* */
    uint8_t bitpool;    /* 2..250 (typically 2..53) */
} sbc_config_t;

typedef struct {
    sbc_config_t cfg;
    /* 10 * M analysis delay lines per channel (max 80 samples per ch). */
    int32_t x[SBC_MAX_CHANNELS][80];
} sbc_encoder_t;

uint32_t sbc_sample_rate_hz(const sbc_config_t* cfg);
uint8_t  sbc_num_blocks(const sbc_config_t* cfg);
uint8_t  sbc_num_subbands(const sbc_config_t* cfg);
uint8_t  sbc_num_channels(const sbc_config_t* cfg);
uint16_t sbc_pcm_frames_per_frame(const sbc_config_t* cfg);
uint16_t sbc_frame_length(const sbc_config_t* cfg);
uint32_t sbc_bitrate_kbps(const sbc_config_t* cfg);

void sbc_encoder_init(sbc_encoder_t* enc, const sbc_config_t* cfg);

/* Encode `sbc_pcm_frames_per_frame(cfg)` interleaved stereo (or mono when
 * mode == SBC_MODE_MONO) S16LE samples into `out`.
 * Returns encoded frame byte count, or 0 on invalid arguments. */
size_t sbc_encode_frame(sbc_encoder_t* enc,
                        const int16_t* pcm_interleaved,
                        uint8_t* out,
                        size_t out_cap);
