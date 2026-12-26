/* cpuboost — Boost Raspberry Pi ARM CPU clock to rated max via VideoCore Mailbox.
 *
 * Pi firmware boots Cortex-A53 at 600 MHz idle clock expecting Linux cpufreq
 * to raise it. EwokOS has no cpufreq governor, leaving Zero 2 W stuck at 60%
 * performance. This tool calls VideoCore property tag SET_CLOCK_RATE (0x38002)
 * on clock_id=3 (ARM) with skip_turbo=0 so firmware raises ARM frequency and
 * voltage cleanly without touching core_freq (250 MHz, needed by mini-UART/SDIO).
 *
 * Usage:
 *   cpuboost          # set ARM clock to firmware-reported max (1000 MHz on Zero 2 W)
 *   cpuboost <MHz>    # set ARM clock to explicit frequency in MHz (e.g. 1000)
 */

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <ewoksys/dma.h>
#include <ewoksys/klog.h>
#include <arch/bcm283x/mailbox.h>

#define MBOX_VC_ALIAS_NONCACHED   0x40000000u
#define MBOX_VC_ALIAS_COHERENT    0xC0000000u

#define PROP_CODE_REQUEST         0x00000000u
#define PROP_CODE_RESPONSE_OK     0x80000000u
#define PROP_RESPONSE_BIT         0x80000000u

#define PROP_TAG_GET_CLOCK_RATE     0x00030002u
#define PROP_TAG_GET_MAX_CLOCK_RATE 0x00030004u
#define PROP_TAG_SET_CLOCK_RATE     0x00038002u
#define PROP_TAG_END                0x00000000u

#define CLOCK_ID_ARM              3u

typedef struct {
    uint32_t buf_size;
    uint32_t code;
    uint32_t tag_id;
    uint32_t val_buf_size;
    uint32_t val_len;
    uint32_t clock_id;
    uint32_t rate_hz;
    uint32_t end_tag;
} __attribute__((aligned(16))) prop_clock_get_t;

typedef struct {
    uint32_t buf_size;
    uint32_t code;
    uint32_t tag_id;
    uint32_t val_buf_size;
    uint32_t val_len;
    uint32_t clock_id;
    uint32_t rate_hz;
    uint32_t skip_turbo;
    uint32_t end_tag;
    uint32_t pad[3];
} __attribute__((aligned(16))) prop_clock_set_t;

static int mbox_call_phys(uint32_t phys) {
    static const uint32_t aliases[2] = {
        MBOX_VC_ALIAS_NONCACHED,
        MBOX_VC_ALIAS_COHERENT
    };
    for (int i = 0; i < 2; i++) {
        mail_message_t msg;
        memset(&msg, 0, sizeof(msg));
        msg.channel = PROPERTY_CHANNEL;
        msg.data = (phys + aliases[i]) >> 4;
        if (bcm283x_mailbox_call_timeout(&msg, 0) == 0)
            return 0;
    }
    return -1;
}

static int arm_clock_get(uint32_t tag_id, uint32_t* out_hz) {
    ewokos_addr_t va = dma_alloc(sizeof(prop_clock_get_t));
    if (va == 0)
        return -1;
    prop_clock_get_t* req = (prop_clock_get_t*)(uintptr_t)va;
    uint32_t phys = (uint32_t)dma_phy_addr(va);
    int rc = -1;

    if (phys != 0) {
        for (int attempt = 0; attempt < 2 && rc != 0; attempt++) {
            memset(req, 0, sizeof(*req));
            req->buf_size = (uint32_t)sizeof(*req);
            req->code = PROP_CODE_REQUEST;
            req->tag_id = tag_id;
            req->val_buf_size = 8u;
            req->val_len = 4u;
            req->clock_id = CLOCK_ID_ARM;
            req->end_tag = PROP_TAG_END;
            if (mbox_call_phys(phys) == 0 &&
                    (req->code & PROP_CODE_RESPONSE_OK) != 0 &&
                    (req->val_len & PROP_RESPONSE_BIT) != 0 &&
                    req->clock_id == CLOCK_ID_ARM) {
                *out_hz = req->rate_hz;
                rc = 0;
            }
        }
    }
    dma_free(va);
    return rc;
}

static int arm_clock_set(uint32_t rate_hz, uint32_t* out_actual_hz) {
    ewokos_addr_t va = dma_alloc(sizeof(prop_clock_set_t));
    if (va == 0)
        return -1;
    prop_clock_set_t* req = (prop_clock_set_t*)(uintptr_t)va;
    uint32_t phys = (uint32_t)dma_phy_addr(va);
    int rc = -1;

    if (phys != 0) {
        for (int attempt = 0; attempt < 2 && rc != 0; attempt++) {
            memset(req, 0, sizeof(*req));
            req->buf_size = (uint32_t)sizeof(*req);
            req->code = PROP_CODE_REQUEST;
            req->tag_id = PROP_TAG_SET_CLOCK_RATE;
            req->val_buf_size = 12u;
            req->val_len = 12u;
            req->clock_id = CLOCK_ID_ARM;
            req->rate_hz = rate_hz;
            req->skip_turbo = 0u; /* allow firmware to raise core/ARM voltage safely */
            req->end_tag = PROP_TAG_END;
            if (mbox_call_phys(phys) == 0 &&
                    (req->code & PROP_CODE_RESPONSE_OK) != 0 &&
                    (req->val_len & PROP_RESPONSE_BIT) != 0 &&
                    req->clock_id == CLOCK_ID_ARM) {
                if (out_actual_hz != NULL)
                    *out_actual_hz = req->rate_hz;
                rc = 0;
            }
        }
    }
    dma_free(va);
    return rc;
}

int main(int argc, char** argv) {
    if (bcm283x_mailbox_init() == 0) {
        slog("cpuboost: bcm283x_mailbox_init failed\n");
        return 1;
    }

    uint32_t cur_hz = 0, max_hz = 0, target_hz = 0, actual_hz = 0;
    (void)arm_clock_get(PROP_TAG_GET_CLOCK_RATE, &cur_hz);
    (void)arm_clock_get(PROP_TAG_GET_MAX_CLOCK_RATE, &max_hz);

    if (argc >= 2) {
        int mhz = atoi(argv[1]);
        if (mhz >= 300 && mhz <= 1500)
            target_hz = (uint32_t)mhz * 1000000u;
    }
    if (target_hz == 0)
        target_hz = (max_hz >= 600000000u) ? max_hz : 1000000000u;

    if (arm_clock_set(target_hz, &actual_hz) != 0) {
        slog("cpuboost: SET_CLOCK_RATE(%u MHz) failed\n", target_hz / 1000000u);
        return 1;
    }

    uint32_t verify_hz = actual_hz;
    (void)arm_clock_get(PROP_TAG_GET_CLOCK_RATE, &verify_hz);
    printf("cpuboost: ARM %u MHz -> %u MHz (max %u MHz)\n",
           cur_hz / 1000000u, verify_hz / 1000000u, max_hz / 1000000u);
    slog("cpuboost: ARM %u MHz -> %u MHz (max %u MHz)\n",
         cur_hz / 1000000u, verify_hz / 1000000u, max_hz / 1000000u);
    return 0;
}
