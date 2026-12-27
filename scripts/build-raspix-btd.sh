#!/usr/bin/env bash
# Build a board-local patched /drivers/raspix/btd for Raspberry Pi Zero 2 W
# WITHOUT modifying upstream EwokOS sources ($(EWOKOS_DIR)).
#
# Enhancements bundled cleanly in this board-local build:
#   1. Synaptics SYN43430B0 / SYN43430A1 firmware auto-selection + SoC GPIO 42
#      BT_ON power sequencing for Raspberry Pi Zero 2 W (model 0x12).
#   2. Post-firmware HCI UART baud upgrade to 921,600 bps (with hardware RTS/CTS)
#      plus stall-free PL011 TX FIFO polling so high-bitrate A2DP audio streams
#      smoothly without starving Bluetooth HID keyboards or mice.
#   3. Live device name resolution: LE active scan without duplicate filtering
#      (delivers SCAN_RSP Complete Local Name + live RSSI), short->complete name
#      upgrade, and UTF-8 device name preservation.
#   4. Full Classic Bluetooth A2DP 1.3 Source + AVDTP 1.3 (Initiator & Acceptor)
#      + High-Fidelity SBC encoder (up to 48 kHz Joint Stereo, Bitpool 53,
#      357 kbps) with SDP Audio Source record, ACL fragmentation, and /dev/bt0
#      PCM write sink for audiod.
set -euo pipefail

: "${EWOKOS_DIR:?EWOKOS_DIR must be set}"
: "${EWOKOS_SDK:?EWOKOS_SDK must be set}"
: "${EWOK_OUT:?EWOK_OUT must be set}"

CC="${EWOK_CC:-aarch64-none-elf-gcc}"
LD="${EWOK_LD:-aarch64-none-elf-ld}"

UPSTREAM_BTD="${EWOKOS_DIR}/system/gui/drivers/btd"
UPSTREAM_BTD_OBJ="${UPSTREAM_BTD}/aarch64"
UPSTREAM_BSP_BT="${EWOKOS_DIR}/hardwares/raspix/system/libs/bsp/src/bsp_bt.c"
UPSTREAM_BSP_SRC="${EWOKOS_DIR}/hardwares/raspix/system/libs/bsp/src"
BOARD_DIR="boards/raspi-zero2w"
FW_DIR="${BOARD_DIR}/bt_firmware"
WORK_DIR="${EWOK_OUT}/btd-src"
OUT_BIN="${EWOK_OUT}/btd"

if [ ! -d "${UPSTREAM_BTD_OBJ}" ]; then
    echo "ERROR: upstream btd objects missing: ${UPSTREAM_BTD_OBJ}" >&2
    echo "Run 'make BOARD=raspi-zero2w ewokos-base' first." >&2
    exit 1
fi
if [ ! -f "${FW_DIR}/SYN43430A1.hcd" ] || [ ! -f "${FW_DIR}/SYN43430B0.hcd" ]; then
    echo "ERROR: missing Synaptics Zero 2 W BT firmware in ${FW_DIR}/" >&2
    exit 1
fi

rm -rf "${WORK_DIR}"
mkdir -p "${WORK_DIR}"
cp "${UPSTREAM_BTD}/btd.c" "${WORK_DIR}/btd.c"
cp "${UPSTREAM_BTD}/btd_le.c" "${WORK_DIR}/btd_le.c"
cp "${UPSTREAM_BTD}/btd_classic.c" "${WORK_DIR}/btd_classic.c"
cp "${UPSTREAM_BTD}/btd_known.c" "${WORK_DIR}/btd_known.c"
cp "${UPSTREAM_BTD}/btd_l2cap.c" "${WORK_DIR}/btd_l2cap.c"
cp "${UPSTREAM_BTD}/btd_int.h" "${WORK_DIR}/btd_int.h"
cp "${UPSTREAM_BSP_BT}" "${WORK_DIR}/bsp_bt.c"
cp "${BOARD_DIR}/btd_sbc.h" "${WORK_DIR}/btd_sbc.h"
cp "${BOARD_DIR}/btd_sbc.c" "${WORK_DIR}/btd_sbc.c"
cp "${BOARD_DIR}/btd_a2dp.h" "${WORK_DIR}/btd_a2dp.h"
cp "${BOARD_DIR}/btd_a2dp.c" "${WORK_DIR}/btd_a2dp.c"

python3 - "${WORK_DIR}" "${FW_DIR}" <<'PY'
import os, sys

work, fw_dir = sys.argv[1], sys.argv[2]

def emit_header(hcd_path, out_path, sym):
    data = open(hcd_path, "rb").read()
    lines = [
        "#pragma once",
        "#include <stdint.h>",
        f"static const uint8_t {sym}[] = {{",
    ]
    for i in range(0, len(data), 16):
        chunk = ", ".join(f"0x{b:02x}" for b in data[i:i+16])
        lines.append(f"    {chunk},")
    lines.append("};")
    lines.append(f"static const uint32_t {sym}_len = {len(data)}u;")
    open(out_path, "w", encoding="utf-8").write("\n".join(lines) + "\n")

emit_header(os.path.join(fw_dir, "SYN43430A1.hcd"), os.path.join(work, "firmware_syn43430a1.h"), "syn43430a1_hcd")
emit_header(os.path.join(fw_dir, "SYN43430B0.hcd"), os.path.join(work, "firmware_syn43430b0.h"), "syn43430b0_hcd")

def patch_file(rel, replacements):
    p = os.path.join(work, rel)
    s = open(p, "r", encoding="utf-8").read()
    for name, old, new in replacements:
        if old not in s:
            raise RuntimeError(f"Patch '{name}' failed: anchor not found in {rel}")
        if s.count(old) != 1:
            raise RuntimeError(f"Patch '{name}' ambiguous ({s.count(old)} matches) in {rel}")
        s = s.replace(old, new, 1)
    open(p, "w", encoding="utf-8").write(s)

# 1. Patch bsp_bt.c:
#    - Include official Synaptics SYN43430A1 & SYN43430B0 patchram headers.
#    - Drive SoC GPIO 42 (BT_ON on Pi Zero 2 W).
#    - Add runtime PL011 baud-rate switcher `bsp_bt_set_baud(baud)` and fast
#      FIFO-polled `bsp_bt_send()` / `bsp_bt_recv()` without 1ms TX stalls.
patch_file("bsp_bt.c", [
    (
        "fw_includes",
        '#include "firmware_43430a1.h"\n',
        '#include "firmware_43430a1.h"\n'
        '#include "firmware_syn43430a1.h"\n'
        '#include "firmware_syn43430b0.h"\n',
    ),
    (
        "zero2w_helpers",
        '#include <arch/bcm283x/mailbox.h>\n',
        '#include <arch/bcm283x/mailbox.h>\n'
        '\n'
        'static int _zero2w_fw_variant = 0; /* 0 = auto/B0, 1 = A1, 2 = B0 */\n'
        'static bool is_pi_zero2w(void) {\n'
        '    uint32_t rev = bcm283x_board_revision();\n'
        '    return ((rev & 0x00800000u) != 0) && (((rev >> 4) & 0xffu) == 0x12u);\n'
        '}\n'
        'void bsp_bt_select_zero2w_fw(const char* local_name, int attempt) {\n'
        '    if (local_name != NULL && (strstr(local_name, "43430A1") != NULL || strstr(local_name, "A1") != NULL)) {\n'
        '        _zero2w_fw_variant = (attempt % 2 == 0) ? 1 : 2;\n'
        '    } else if (local_name != NULL && (strstr(local_name, "B0") != NULL || strstr(local_name, "43436") != NULL)) {\n'
        '        _zero2w_fw_variant = (attempt % 2 == 0) ? 2 : 1;\n'
        '    } else {\n'
        '        _zero2w_fw_variant = (attempt % 2 == 0) ? 2 : 1;\n'
        '    }\n'
        '}\n',
    ),
    (
        "bt_shutdown_gpio42",
        '''    slog("bluetooth init assert_bt_on\\n");
    bcm283x_mailbox_gpio_config(0, true, false);
    usleep(hard_pulse ? 300000 : 100000);
    slog("bluetooth init deassert_bt_on\\n");
    bcm283x_mailbox_gpio_config(0, true, true);
    usleep(hard_pulse ? 300000 : 100000);''',
        '''    slog("bluetooth init assert_bt_on\\n");
    if (is_pi_zero2w()) {
        bcm283x_gpio_init();
        bcm283x_gpio_config(42, GPIO_FUNC_OUTPUT);
        bcm283x_gpio_write(42, 0);
    } else {
        bcm283x_mailbox_gpio_config(0, true, false);
    }
    usleep(hard_pulse ? 300000 : 250000);
    slog("bluetooth init deassert_bt_on\\n");
    if (is_pi_zero2w()) {
        bcm283x_gpio_write(42, 1);
    } else {
        bcm283x_mailbox_gpio_config(0, true, true);
    }
    usleep(hard_pulse ? 300000 : 250000);''',
    ),
    (
        "bt_power_off_gpio42",
        '''void bsp_bt_power_off(void) {
    /* expgpio 0 low: BT core off, WL_ON untouched. */
    _transport_up = false;
    bcm283x_mailbox_gpio_config(0, true, false);
    usleep(100000);
}''',
        '''void bsp_bt_power_off(void) {
    /* Zero 2 W GPIO 42 (or expgpio 0 on Pi 3B/4B) low: BT core off, WL_ON untouched. */
    _transport_up = false;
    if (is_pi_zero2w()) {
        bcm283x_gpio_init();
        bcm283x_gpio_config(42, GPIO_FUNC_OUTPUT);
        bcm283x_gpio_write(42, 0);
    } else {
        bcm283x_mailbox_gpio_config(0, true, false);
    }
    usleep(100000);
}''',
    ),
    (
        "pl011_flush_fifo",
        '''    if (bcm283x_pl011_uart_init_bt() != 0) {
        slog("bluetooth init uart_init_failed\\n");
        return -1;
    }''',
        '''    /* Disable UART0 + clear LCRH.FEN to flush any stale TX/RX FIFO bytes
       left behind by a previous wedged session before re-initing PL011. */
    put32((uintptr_t)_mmio_base + UART0_BASE_OFF + 0x30u, 0u);
    put32((uintptr_t)_mmio_base + UART0_BASE_OFF + 0x2cu, 0u);
    usleep(10000);
    if (bcm283x_pl011_uart_init_bt() != 0) {
        slog("bluetooth init uart_init_failed\\n");
        return -1;
    }''',
    ),
    (
        "fast_pl011_tx_rx",
        '''int bsp_bt_send(uint8_t pkt_type, const uint8_t* data, size_t len) {
    size_t i;

    if (!_transport_up || (len > 0 && data == NULL)) {
        return -1;
    }

    bcm283x_pl011_uart_send(pkt_type);
    for (i = 0; i < len; ++i) {
        bcm283x_pl011_uart_send(data[i]);
    }
    return 0;
}

int bsp_bt_recv(uint32_t timeout_ms) {
    if (!_transport_up) {
        return -1;
    }
    return bcm283x_pl011_uart_recv(timeout_ms);
}''',
        '''int bsp_bt_set_baud(uint32_t baud_rate) {
    if (!_transport_up || _mmio_base == 0 || baud_rate == 0) return -1;
    uint32_t clk = bcm283x_pl011_uart_clock_hz();
    uint32_t div = 16u * baud_rate;
    if (clk < div) return -1;
    uint32_t ibrd = clk / div;
    uint32_t rem  = clk % div;
    uint32_t fbrd = ((rem * 64u) + (div / 2u)) / div;
    if (fbrd >= 64u) { ibrd += fbrd / 64u; fbrd %= 64u; }
    if (ibrd == 0) return -1;
    for (int w = 0; w < 2000 && (get32(UART0_FR_REG) & (1u << 3)); ++w) { usleep(100); }
    put32((uintptr_t)_mmio_base + UART0_BASE_OFF + 0x30u, 0u);
    put32((uintptr_t)_mmio_base + UART0_BASE_OFF + 0x44u, 0x7ffu);
    put32((uintptr_t)_mmio_base + UART0_BASE_OFF + 0x24u, ibrd);
    put32((uintptr_t)_mmio_base + UART0_BASE_OFF + 0x28u, fbrd);
    put32((uintptr_t)_mmio_base + UART0_BASE_OFF + 0x2cu, (1u << 4) | (1u << 5) | (1u << 6));
    put32((uintptr_t)_mmio_base + UART0_BASE_OFF + 0x30u, (1u << 0) | (1u << 8) | (1u << 9) | (1u << 14) | (1u << 15));
    slog("bluetooth pl011 baud=%u clk=%u ibrd=%u fbrd=%u\\n", baud_rate, clk, ibrd, fbrd);
    return 0;
}

static inline void bsp_bt_put_byte_fast(uint8_t c) {
    int spins = 0;
    while ((get32(UART0_FR_REG) & (1u << 5)) != 0) {
        if (++spins >= 4096) {
            usleep(100);
            spins = 0;
        }
    }
    put32((uintptr_t)_mmio_base + UART0_BASE_OFF + 0x00u, c);
}

int bsp_bt_send(uint8_t pkt_type, const uint8_t* data, size_t len) {
    size_t i;

    if (!_transport_up || _mmio_base == 0 || (len > 0 && data == NULL)) {
        return -1;
    }

    bsp_bt_put_byte_fast(pkt_type);
    for (i = 0; i < len; ++i) {
        bsp_bt_put_byte_fast(data[i]);
    }
    return 0;
}

int bsp_bt_recv(uint32_t timeout_ms) {
    if (!_transport_up || _mmio_base == 0) {
        return -1;
    }
    if (timeout_ms == 0) {
        if ((get32(UART0_FR_REG) & (1u << 4)) != 0) {
            return -1;
        }
        return (int)(get32((uintptr_t)_mmio_base + UART0_BASE_OFF + 0x00u) & 0xffu);
    }
    return bcm283x_pl011_uart_recv(timeout_ms);
}''',
    ),
    (
        "zero2w_synaptics_fw",
        '''    case BCM283X_BT_43430:
        /* CYW43430A1: Pi 3B / Zero W / Zero 2 W (firmware_43430a1.h) */
        *data = bcm43430a1_hcd;
        *len = bcm43430a1_hcd_len;
        return;''',
        '''    case BCM283X_BT_43430:
        if (is_pi_zero2w()) {
            if (_zero2w_fw_variant == 1) {
                slog("bluetooth fw select=SYN43430A1.hcd (%u B)\\n", syn43430a1_hcd_len);
                *data = syn43430a1_hcd;
                *len = syn43430a1_hcd_len;
            } else {
                slog("bluetooth fw select=SYN43430B0.hcd (%u B)\\n", syn43430b0_hcd_len);
                *data = syn43430b0_hcd;
                *len = syn43430b0_hcd_len;
            }
            return;
        }
        /* CYW43430A1: Pi 3B / Zero W (firmware_43430a1.h) */
        *data = bcm43430a1_hcd;
        *len = bcm43430a1_hcd_len;
        return;''',
    ),
])

# 2. Patch btd.c:
#    - Zero 2 W firmware selector + 921,600 bps post-firmware UART upgrade.
#    - Save controller `_acl_pkt_len` from HCI_Read_Buffer_Size.
#    - Atomic H4 UART TX/RX (`SYS_IPC_DISABLE` around `bt_hci_send_packet` and
#      `bt_poll_once` raw UART reads) + main-loop deferral of `disconnect`,
#      `unpair` teardown, and Classic `connect`/`pair` so `dev.cmd` IPC
#      interrupts NEVER interleave or steal H4 bytes once a device is connected.
#    - Register `dev.write = bt_write` -> `bt_a2dp_write_pcm`, run `bt_a2dp_step()`,
#      keep `bt_loop` tightly polled while A2DP is streaming, and add
#      `a2dp_state`, `a2dp_open`, `a2dp_close` devcmds.
patch_file("btd.c", [
    (
        "btd_a2dp_include",
        '#include "btd_int.h"\n',
        '#include "btd_int.h"\n#include "btd_a2dp.h"\n\nuint16_t _acl_pkt_len = 260u;\nuint32_t _bt_uart_baud = 115200u;\n\nextern void bt_scan_stop_now_sync(void);\n\n#define BT_DISC_QUEUE_MAX 8\nstatic uint16_t _disc_queue[BT_DISC_QUEUE_MAX];\nstatic int _disc_queue_len = 0;\n\ntypedef struct {\n    bool active;\n    bool auth_only;\n    bool pair;\n    uint16_t handle;\n    uint8_t addr[6];\n    char pin[17];\n} bt_classic_conn_req_t;\nstatic bt_classic_conn_req_t _classic_conn_req;\n\nstatic void bt_queue_disconnect(uint16_t handle) {\n    int i;\n    bool guarded;\n    if (handle == 0) {\n        return;\n    }\n    guarded = (syscall0(SYS_IPC_DISABLE) == 0);\n    for (i = 0; i < _disc_queue_len; ++i) {\n        if (_disc_queue[i] == handle) {\n            if (guarded) syscall0(SYS_IPC_ENABLE);\n            return;\n        }\n    }\n    if (_disc_queue_len < BT_DISC_QUEUE_MAX) {\n        _disc_queue[_disc_queue_len++] = handle;\n    }\n    if (guarded) {\n        syscall0(SYS_IPC_ENABLE);\n    }\n}\n',
    ),
    (
        "btd_hci_send_ipc_guard",
        '''int bt_hci_send_packet(uint8_t pkt_type, const uint8_t* data, size_t len) {
    return bsp_bt_send(pkt_type, data, len);
}''',
        '''int bt_hci_send_packet(uint8_t pkt_type, const uint8_t* data, size_t len) {
    /* One-shot IPC disable (same contract as bt_emit): guarantees no dev.cmd
       IPC interrupt can interleave bytes into an in-flight H4 packet on PL011. */
    bool guarded = (syscall0(SYS_IPC_DISABLE) == 0);
    int ret = bsp_bt_send(pkt_type, data, len);
    if (guarded) {
        syscall0(SYS_IPC_ENABLE);
    }
    return ret;
}''',
    ),
    (
        "btd_poll_once_ipc_guard",
        '''int bt_poll_once(uint32_t first_timeout_ms) {
    int pkt_type;
    uint8_t hdr[4];
    uint8_t payload[MAX_HCI_PAYLOAD];
    uint16_t acl_len;

    /* bsp_bt_recv reports "no byte" while the transport is down, so a poll
       before/after a failed bring-up is a safe no-op */
    pkt_type = bt_uart_recv_timeout(first_timeout_ms);
    if (pkt_type < 0) {
        return 0;
    }

    ++_wait_debug.packets_seen;
    _wait_debug.last_pkt_type = (uint8_t)pkt_type;

    if (pkt_type == HCI_PKT_EVENT) {
        ++_wait_debug.event_packets;
        if (bt_recv_exact(hdr, 2, BT_UART_PKT_FOLLOW_TIMEOUT_MS) != 0) {
            slog("bluetooth poll event_header_timeout %s\\n", bt_diag_str());
            return -1;
        }
        if (bt_recv_exact(payload, hdr[1], BT_UART_PKT_FOLLOW_TIMEOUT_MS) != 0) {
            slog("bluetooth poll event_payload_timeout evt=0x%02x len=%u %s\\n",
                hdr[0], hdr[1], bt_diag_str());
            return -1;
        }
        bt_handle_event(hdr[0], payload, hdr[1]);
        return 1;
    }

    if (pkt_type == HCI_PKT_ACL) {
        uint16_t handle;
        uint8_t pb;

        ++_wait_debug.acl_packets;
        if (bt_recv_exact(hdr, 4, BT_UART_PKT_FOLLOW_TIMEOUT_MS) != 0) {
            slog("bluetooth poll acl_header_timeout %s\\n", bt_diag_str());
            return -1;
        }
        acl_len = (uint16_t)hdr[2] | ((uint16_t)hdr[3] << 8);
        handle = (uint16_t)(((uint16_t)hdr[0] | ((uint16_t)hdr[1] << 8)) & 0x0fff);
        pb = (uint8_t)((hdr[1] >> 4) & 0x03);

        {
            uint8_t fragment[4 + L2CAP_MTU_DEFAULT];
            if (acl_len > sizeof(fragment)) {
                bt_drop_bytes(acl_len);
                return 1;
            }
            if (bt_recv_exact(fragment, acl_len, BT_UART_PKT_FOLLOW_TIMEOUT_MS) != 0) {
                slog("bluetooth poll acl_payload_timeout h=0x%04x\\n", handle);
                return -1;
            }
            l2cap_recv_acl(handle, pb, fragment, acl_len);
        }
        return 1;
    }

    ++_wait_debug.other_packets;

    return 1;
}''',
        '''int bt_poll_once(uint32_t first_timeout_ms) {
    uint64_t deadline = first_timeout_ms > 0 ? (kernel_tic_ms(0) + first_timeout_ms) : 0;

    for (;;) {
        uint8_t hdr[4];
        uint8_t payload[MAX_HCI_PAYLOAD];
        uint8_t fragment[4 + L2CAP_MTU_DEFAULT];
        bool guarded = (syscall0(SYS_IPC_DISABLE) == 0);
        int pkt_type = bt_uart_recv_timeout(0);

        if (pkt_type < 0) {
            if (guarded) {
                syscall0(SYS_IPC_ENABLE);
            }
            if (first_timeout_ms == 0 || kernel_tic_ms(0) >= deadline) {
                return 0;
            }
            usleep(1000);
            continue;
        }

        ++_wait_debug.packets_seen;
        _wait_debug.last_pkt_type = (uint8_t)pkt_type;

        if (pkt_type == HCI_PKT_EVENT) {
            ++_wait_debug.event_packets;
            if (bt_recv_exact(hdr, 2, BT_UART_PKT_FOLLOW_TIMEOUT_MS) != 0) {
                if (guarded) syscall0(SYS_IPC_ENABLE);
                slog("bluetooth poll event_header_timeout %s\\n", bt_diag_str());
                return -1;
            }
            if (bt_recv_exact(payload, hdr[1], BT_UART_PKT_FOLLOW_TIMEOUT_MS) != 0) {
                if (guarded) syscall0(SYS_IPC_ENABLE);
                slog("bluetooth poll event_payload_timeout evt=0x%02x len=%u %s\\n",
                    hdr[0], hdr[1], bt_diag_str());
                return -1;
            }
            /* Release IPC lock BEFORE dispatching event handlers (which may
               call vfsd for bt.json saves or wake readers). */
            if (guarded) {
                syscall0(SYS_IPC_ENABLE);
            }
            bt_handle_event(hdr[0], payload, hdr[1]);
            return 1;
        }

        if (pkt_type == HCI_PKT_ACL) {
            uint16_t acl_len;
            uint16_t handle;
            uint8_t pb;

            ++_wait_debug.acl_packets;
            if (bt_recv_exact(hdr, 4, BT_UART_PKT_FOLLOW_TIMEOUT_MS) != 0) {
                if (guarded) syscall0(SYS_IPC_ENABLE);
                slog("bluetooth poll acl_header_timeout %s\\n", bt_diag_str());
                return -1;
            }
            acl_len = (uint16_t)hdr[2] | ((uint16_t)hdr[3] << 8);
            handle = (uint16_t)(((uint16_t)hdr[0] | ((uint16_t)hdr[1] << 8)) & 0x0fff);
            pb = (uint8_t)((hdr[1] >> 4) & 0x03);

            if (acl_len > sizeof(fragment)) {
                bt_drop_bytes(acl_len);
                if (guarded) syscall0(SYS_IPC_ENABLE);
                return 1;
            }
            if (bt_recv_exact(fragment, acl_len, BT_UART_PKT_FOLLOW_TIMEOUT_MS) != 0) {
                if (guarded) syscall0(SYS_IPC_ENABLE);
                slog("bluetooth poll acl_payload_timeout h=0x%04x\\n", handle);
                return -1;
            }
            if (guarded) {
                syscall0(SYS_IPC_ENABLE);
            }
            l2cap_recv_acl(handle, pb, fragment, acl_len);
            return 1;
        }

        ++_wait_debug.other_packets;
        if (guarded) {
            syscall0(SYS_IPC_ENABLE);
        }
        return 1;
    }
}''',
    ),
    (
        "btd_defer_classic_connect",
        '''    if (dev->connected) {
        if (pair) {
            memset(&_pending, 0, sizeof(_pending));
            _pending.type = BT_PENDING_PAIR;
            memcpy(_pending.addr, addr, 6);
            _pending.handle = dev->handle;
            strncpy(_pending.pin, (pin != NULL && pin[0] != 0) ? pin : "0000", sizeof(_pending.pin) - 1);
            bt_hci_auth_request(dev->handle);
            if (ret_text != NULL && ret_text_sz != 0) {
                snprintf(ret_text, ret_text_sz, "pair_wait_auth %s\\n", addr_str);
            }
            return 0;
        }
        if (ret_text != NULL && ret_text_sz != 0) {
            snprintf(ret_text, ret_text_sz, "connect_ok %s handle=0x%04X\\n", addr_str, dev->handle);
        }
        return 0;
    }

    memset(&_pending, 0, sizeof(_pending));
    _pending.type = pair ? BT_PENDING_PAIR : BT_PENDING_CONNECT;
    memcpy(_pending.addr, addr, 6);
    strncpy(_pending.pin, (pin != NULL && pin[0] != 0) ? pin : "0000", sizeof(_pending.pin) - 1);

    ret = bt_hci_create_connection(dev);
    if (ret != 0) {
        bt_clear_pending();
        if (ret_text != NULL && ret_text_sz != 0) {
            snprintf(ret_text, ret_text_sz, "%s_fail %s status=%d\\n", action, addr_str, ret);
        }
        return ret;
    }''',
        '''    (void)ret;
    if (dev->connected) {
        if (pair) {
            memset(&_pending, 0, sizeof(_pending));
            _pending.type = BT_PENDING_PAIR;
            memcpy(_pending.addr, addr, 6);
            _pending.handle = dev->handle;
            strncpy(_pending.pin, (pin != NULL && pin[0] != 0) ? pin : "0000", sizeof(_pending.pin) - 1);
            memset(&_classic_conn_req, 0, sizeof(_classic_conn_req));
            _classic_conn_req.active = true;
            _classic_conn_req.auth_only = true;
            _classic_conn_req.pair = true;
            _classic_conn_req.handle = dev->handle;
            memcpy(_classic_conn_req.addr, addr, 6);
            if (ret_text != NULL && ret_text_sz != 0) {
                snprintf(ret_text, ret_text_sz, "pair_wait_auth %s\\n", addr_str);
            }
            return 0;
        }
        if (ret_text != NULL && ret_text_sz != 0) {
            snprintf(ret_text, ret_text_sz, "connect_ok %s handle=0x%04X\\n", addr_str, dev->handle);
        }
        return 0;
    }

    /* Stop any running discovery and defer HCI_Create_Connection to bt_loop so
       bt_scan_stop_now_sync() cleanly stops Inquiry/LE scan before paging and
       dev.cmd never touches UART0 from IPC interrupt context. */
    (void)bt_stop_scan();
    memset(&_pending, 0, sizeof(_pending));
    _pending.type = pair ? BT_PENDING_PAIR : BT_PENDING_CONNECT;
    memcpy(_pending.addr, addr, 6);
    strncpy(_pending.pin, (pin != NULL && pin[0] != 0) ? pin : "0000", sizeof(_pending.pin) - 1);

    memset(&_classic_conn_req, 0, sizeof(_classic_conn_req));
    _classic_conn_req.active = true;
    _classic_conn_req.auth_only = false;
    _classic_conn_req.pair = pair;
    memcpy(_classic_conn_req.addr, addr, 6);
    strncpy(_classic_conn_req.pin, _pending.pin, sizeof(_classic_conn_req.pin) - 1);''',
    ),
    (
        "btd_unpair_defer_disconnect",
        '''    if (dev != NULL && dev->connected) {
        bt_hci_disconnect(dev->handle);
    }
    for (s = 0; s < MAX_LE_SESSIONS; ++s) {
        if (_les[s].le.handle_valid && bt_addr_equal(_les[s].le.addr, addr)) {
            bt_hci_disconnect(_les[s].le.handle);
        }
    }''',
        '''    if (dev != NULL && dev->connected && dev->handle != 0) {
        bt_queue_disconnect(dev->handle);
    }
    for (s = 0; s < MAX_LE_SESSIONS; ++s) {
        if (_les[s].le.handle_valid && bt_addr_equal(_les[s].le.addr, addr)) {
            bt_queue_disconnect(_les[s].le.handle);
        }
    }''',
    ),
    (
        "btd_disconnect_target_full",
        '''static int bt_disconnect_target(const char* arg, char* ret_text, size_t ret_text_sz) {
    uint8_t addr[6];
    bt_device_t* dev = NULL;
    uint16_t handle;
    char* endptr;
    unsigned long value;

    if (bt_parse_addr(arg, addr)) {
        dev = bt_find_device(addr, false);
        if (dev == NULL || !dev->connected) {
            if (ret_text != NULL && ret_text_sz != 0) {
                snprintf(ret_text, ret_text_sz, "disconnect_fail %s reason=not_connected\\n", arg);
            }
            return -1;
        }
        handle = dev->handle;
    }
    else {
        value = strtoul(arg, &endptr, 0);
        if (*arg == 0 || *endptr != 0 || value > 0xffffUL) {
            if (ret_text != NULL && ret_text_sz != 0) {
                snprintf(ret_text, ret_text_sz, "disconnect_fail %s reason=bad_arg\\n", arg);
            }
            return -1;
        }
        handle = (uint16_t)value;
    }

    /* fire-and-forget: the link teardown rides the Disconnection Complete
       event like any other drop; a rejection surfaces through the async
       command-status handler (_disc_pending_handle) */
    bt_hci_disconnect(handle);
    _disc_pending_handle = handle;
    if (ret_text != NULL && ret_text_sz != 0) {
        snprintf(ret_text, ret_text_sz, "disconnect_begin handle=0x%04X\\n", handle);
    }
    return 0;
}''',
        '''static int bt_disconnect_target(const char* arg, char* ret_text, size_t ret_text_sz) {
    uint8_t addr[6];
    bt_device_t* dev = NULL;
    uint16_t handle = 0;
    bool cancelled = false;
    char* endptr;
    unsigned long value;

    if (bt_parse_addr(arg, addr)) {
        int s;
        dev = bt_find_device(addr, false);
        if (dev != NULL && dev->connected && dev->handle != 0) {
            handle = dev->handle;
            bt_queue_disconnect(dev->handle);
        }
        /* Also match active BLE sessions directly in case dev->handle was not
           synced or a dual-identity peripheral connected under its LE session. */
        for (s = 0; s < MAX_LE_SESSIONS; ++s) {
            if (_les[s].le.handle_valid && bt_addr_equal(_les[s].le.addr, addr)) {
                if (handle == 0) {
                    handle = _les[s].le.handle;
                }
                bt_queue_disconnect(_les[s].le.handle);
            }
        }
        if (_le_req_active && bt_addr_equal(_le_req_addr, addr)) {
            _le_req_active = false;
            cancelled = true;
        }
        if (_classic_conn_req.active && bt_addr_equal(_classic_conn_req.addr, addr)) {
            _classic_conn_req.active = false;
            cancelled = true;
        }
        if (_pending.type != BT_PENDING_NONE && bt_addr_equal(_pending.addr, addr)) {
            bt_clear_pending();
            cancelled = true;
        }
        if (handle == 0 && !cancelled) {
            if (ret_text != NULL && ret_text_sz != 0) {
                snprintf(ret_text, ret_text_sz, "disconnect_fail %s reason=not_connected\\n", arg);
            }
            return -1;
        }
        if (handle != 0) {
            _disc_pending_handle = handle;
            if (ret_text != NULL && ret_text_sz != 0) {
                snprintf(ret_text, ret_text_sz, "disconnect_begin handle=0x%04X\\n", handle);
            }
        } else {
            if (ret_text != NULL && ret_text_sz != 0) {
                snprintf(ret_text, ret_text_sz, "disconnect_begin cancelled=1\\n");
            }
        }
        return 0;
    }

    value = strtoul(arg, &endptr, 0);
    if (*arg == 0 || *endptr != 0 || value == 0 || value > 0xffffUL) {
        if (ret_text != NULL && ret_text_sz != 0) {
            snprintf(ret_text, ret_text_sz, "disconnect_fail %s reason=bad_arg\\n", arg);
        }
        return -1;
    }
    handle = (uint16_t)value;
    bt_queue_disconnect(handle);
    _disc_pending_handle = handle;
    if (ret_text != NULL && ret_text_sz != 0) {
        snprintf(ret_text, ret_text_sz, "disconnect_begin handle=0x%04X\\n", handle);
    }
    return 0;
}''',
    ),
    (
        "btd_mark_all_disc_reset_a2dp_and_queues",
        '''    bt_hid_stack_reset();
}''',
        '''    bt_a2dp_stop(false);
    _disc_queue_len = 0;
    _classic_conn_req.active = false;
    bt_hid_stack_reset();
}''',
    ),
    (
        "btd_deferred_cmds_step_helper",
        '''int bt_loop(vdevice_t* dev, void* p) {''',
        '''/* Execute deferred disconnect & classic connect/pair requests queued by
   dev.cmd IPC handlers. Running them here in bt_loop main context avoids
   all UART H4 races and guarantees active Inquiry/LE scan slices are stopped
   synchronously before HCI_Create_Connection is issued. */
static void bt_deferred_cmds_step(void) {
    uint16_t disc_local[BT_DISC_QUEUE_MAX];
    int disc_n = 0;
    bt_classic_conn_req_t conn_local;
    bool guarded;
    int i;

    memset(&conn_local, 0, sizeof(conn_local));
    guarded = (syscall0(SYS_IPC_DISABLE) == 0);
    if (_disc_queue_len > 0) {
        disc_n = _disc_queue_len;
        memcpy(disc_local, _disc_queue, (size_t)disc_n * sizeof(uint16_t));
        _disc_queue_len = 0;
    }
    if (_classic_conn_req.active) {
        conn_local = _classic_conn_req;
        _classic_conn_req.active = false;
    }
    if (guarded) {
        syscall0(SYS_IPC_ENABLE);
    }

    for (i = 0; i < disc_n; ++i) {
        uint16_t h = disc_local[i];
        if (bt_a2dp_owns_handle(h)) {
            bt_a2dp_stop(true);
        }
        slog("bluetooth deferred_disconnect handle=0x%04x\\n", h);
        bt_hci_disconnect(h);
    }

    if (conn_local.active && _ready) {
        if (conn_local.auth_only) {
            bt_hci_auth_request(conn_local.handle);
        } else {
            bt_device_t* dev;
            char addr_str[24];
            bt_scan_stop_now_sync();
            dev = bt_find_device(conn_local.addr, true);
            bt_addr_to_str(conn_local.addr, addr_str, sizeof(addr_str));
            if (dev == NULL || bt_hci_create_connection(dev) != 0) {
                bt_clear_pending();
                bt_emit("%s_fail %s status=-1\\n",
                        conn_local.pair ? "pair" : "connect", addr_str);
            }
        }
    }
}

int bt_loop(vdevice_t* dev, void* p) {''',
    ),
    (
        "save_acl_pkt_len",
        '''    if (bt_hci_command_sync_ret(HCI_OGF_INFO, HCI_OCF_READ_BUFFER_SIZE, NULL, 0,
            1000, buf_ret, sizeof(buf_ret), &buf_ret_len) == 0 && buf_ret_len >= 5) {
        _acl_credits = (uint16_t)buf_ret[3] | ((uint16_t)buf_ret[4] << 8);
    }''',
        '''    if (bt_hci_command_sync_ret(HCI_OGF_INFO, HCI_OCF_READ_BUFFER_SIZE, NULL, 0,
            1000, buf_ret, sizeof(buf_ret), &buf_ret_len) == 0 && buf_ret_len >= 5) {
        uint16_t pkt_len = (uint16_t)buf_ret[0] | ((uint16_t)buf_ret[1] << 8);
        if (pkt_len >= 64u && pkt_len <= 1021u) {
            _acl_pkt_len = pkt_len;
        }
        _acl_credits = (uint16_t)buf_ret[3] | ((uint16_t)buf_ret[4] << 8);
        slog("bluetooth acl_buf pkt_len=%u credits=%u\\n", _acl_pkt_len, _acl_credits);
    }''',
    ),
    (
        "decl_zero2w_selector",
        'static int bt_driver_init(void) {',
        'extern void bsp_bt_select_zero2w_fw(const char* local_name, int attempt);\n'
        'extern int bsp_bt_set_baud(uint32_t baud_rate);\n'
        'static int _zero2w_fw_attempt = 0;\n'
        '\n'
        'static int bt_driver_init(void) {',
    ),
    (
        "probe_local_name",
        '''    usleep(100000); /* Broadcom reset-completion settling time */

    ret = bt_load_firmware();''',
        '''    usleep(100000); /* Broadcom reset-completion settling time */
    _bt_uart_baud = 115200u;

    {
        uint8_t name_ret[248];
        uint8_t name_len = 0;
        char rom_name[64];
        memset(name_ret, 0, sizeof(name_ret));
        memset(rom_name, 0, sizeof(rom_name));
        if (bt_hci_command_sync_ret(HCI_OGF_HOST_CTRL, 0x0014, NULL, 0,
                1000, name_ret, sizeof(name_ret), &name_len) == 0 && name_len > 0) {
            size_t n = name_len < sizeof(rom_name) - 1 ? name_len : sizeof(rom_name) - 1;
            memcpy(rom_name, name_ret, n);
            rom_name[n] = '\\0';
            slog("bluetooth init rom_local_name=%s attempt=%d\\n", rom_name, _zero2w_fw_attempt);
        } else {
            slog("bluetooth init rom_local_name=<unavailable> attempt=%d\\n", _zero2w_fw_attempt);
        }
        bsp_bt_select_zero2w_fw(rom_name, _zero2w_fw_attempt++);
    }

    ret = bt_load_firmware();''',
    ),
    (
        "upgrade_uart_baud_921600",
        '''    usleep(100000); /* settle the successful post-firmware Reset */
    ret = bt_configure_controller();''',
        '''    usleep(100000); /* settle the successful post-firmware Reset */
    /* Upgrade Broadcom/Synaptics HCI UART to 921,600 bps (with hardware RTS/CTS)
       so high-bitrate 357 kbps SBC A2DP audio streams smoothly alongside HID. */
    {
        const uint32_t target_baud = 921600u;
        uint8_t bp[6] = {
            0x00u, 0x00u,
            (uint8_t)(target_baud & 0xffu),
            (uint8_t)((target_baud >> 8) & 0xffu),
            (uint8_t)((target_baud >> 16) & 0xffu),
            (uint8_t)((target_baud >> 24) & 0xffu)
        };
        if (bt_hci_command_sync(0x3fu, 0x0018u, bp, sizeof(bp), 1000) == 0) {
            usleep(20000);
            if (bsp_bt_set_baud(target_baud) == 0) {
                usleep(20000);
                bt_uart_flush();
                if (bt_hci_command_sync(HCI_OGF_INFO, HCI_OCF_READ_LOCAL_VERSION, NULL, 0, 500) == 0) {
                    _bt_uart_baud = target_baud;
                    slog("bluetooth hci_baud_upgraded=%u\\n", _bt_uart_baud);
                } else {
                    slog("bluetooth hci_baud_verify_failed reverting_to_115200\\n");
                    (void)bsp_bt_set_baud(115200u);
                    _bt_uart_baud = 115200u;
                }
            }
        }
    }
    ret = bt_configure_controller();''',
    ),
    (
        "a2dp_devcmds",
        '''        snprintf(ret, ret_sz, "hid_state active=0 le_supported=%d le_state=%d "
                "mouse_subs=%d\\n", _le_supported ? 1 : 0, (int)_le.state,
                sub_cnt);
    }
    else {''',
        '''        snprintf(ret, ret_sz, "hid_state active=0 le_supported=%d le_state=%d "
                "mouse_subs=%d\\n", _le_supported ? 1 : 0, (int)_le.state,
                sub_cnt);
    }
    else if (strcmp(cmd, "a2dp_state") == 0) {
        bt_a2dp_format_state(ret, ret_sz);
    }
    else if (strcmp(cmd, "a2dp_open") == 0) {
        uint8_t addr[6];
        bt_device_t* dev;
        if (arg1 == NULL || !bt_parse_addr(arg1, addr)) {
            snprintf(ret, ret_sz, "a2dp_open_fail reason=bad_addr\\n");
            return 0;
        }
        dev = bt_find_device(addr, false);
        if (dev == NULL || !dev->connected || dev->handle == 0) {
            snprintf(ret, ret_sz, "a2dp_open_fail reason=not_connected\\n");
            return 0;
        }
        bt_a2dp_start(dev->handle, dev->addr, false);
        snprintf(ret, ret_sz, "a2dp_open_begin %s handle=0x%04X\\n", arg1, dev->handle);
    }
    else if (strcmp(cmd, "a2dp_close") == 0) {
        if (!bt_a2dp_is_active()) {
            snprintf(ret, ret_sz, "a2dp_close_fail reason=no_session\\n");
            return 0;
        }
        bt_a2dp_stop(true);
        snprintf(ret, ret_sz, "a2dp_close_ok\\n");
    }
    else {''',
    ),
    (
        "bt_dev_cmd_8k_buf",
        '''static char* bt_dev_cmd(vdevice_t* dev, int from_pid, int argc, char** argv, void* p) {
    char* ret = (char*)malloc(BT_CMD_RET_SZ);
    if (ret == NULL) {
        return NULL;
    }
    memset(ret, 0, BT_CMD_RET_SZ);

    (void)dev;
    (void)from_pid;
    (void)p;''',
        '''#define BT_CMD_RET_SZ_BIG 8192

static char* bt_dev_cmd(vdevice_t* dev, int from_pid, int argc, char** argv, void* p) {
    char* ret = (char*)malloc(BT_CMD_RET_SZ_BIG);
    if (ret == NULL) {
        return NULL;
    }
    memset(ret, 0, BT_CMD_RET_SZ_BIG);

    (void)dev;
    (void)from_pid;
    (void)p;''',
    ),
    (
        "bt_dev_cmd_8k_calls",
        '''        snprintf(ret, BT_CMD_RET_SZ, "%s\\n", argv[0]);
        return ret;
    }

    if (bt_handle_cmd_args(argc, argv, ret, BT_CMD_RET_SZ) != 0) {
        return ret;
    }
    if (ret[0] == 0) {
        snprintf(ret, BT_CMD_RET_SZ, "ok");
    }''',
        '''        snprintf(ret, BT_CMD_RET_SZ_BIG, "%s\\n", argv[0]);
        return ret;
    }

    if (bt_handle_cmd_args(argc, argv, ret, BT_CMD_RET_SZ_BIG) != 0) {
        return ret;
    }
    if (ret[0] == 0) {
        snprintf(ret, BT_CMD_RET_SZ_BIG, "ok");
    }''',
    ),
    (
        "bt_list_devices_prioritize_classic_audio",
        '''static void bt_list_devices_ret(char* ret, size_t ret_sz) {
    uint64_t now = kernel_tic_ms(0);
    int i;
    int count = 0;

    for (i = 0; i < MAX_BT_DEVICES; ++i) {
        if (!_devices[i].used || !bt_device_present(&_devices[i], now)) {
            continue;
        }
        bt_ret_append_device_line(i, ret, ret_sz, "device", &_devices[i]);
        ++count;
    }
    bt_ret_append(ret, ret_sz, "devices_done count=%d\\n", count);
}''',
        '''static void bt_list_devices_ret(char* ret, size_t ret_sz) {
    uint64_t now = kernel_tic_ms(0);
    int pass;
    int i;
    int count = 0;

    /* Pass 0: connected, paired, classic BR/EDR, or audio devices first so
       headsets/speakers (AirPods Max, Sony, JBL, etc.) are never crowded out.
       Pass 1: remaining unbonded LE-only devices. */
    for (pass = 0; pass < 2; ++pass) {
        for (i = 0; i < MAX_BT_DEVICES; ++i) {
            bool prio;
            if (!_devices[i].used || !bt_device_present(&_devices[i], now)) {
                continue;
            }
            prio = _devices[i].connected || _devices[i].has_link_key ||
                   _devices[i].has_ltk || _devices[i].classic ||
                   bt_dev_is_audio_sink(&_devices[i]);
            if ((pass == 0) != prio) {
                continue;
            }
            bt_ret_append_device_line(i, ret, ret_sz, "device", &_devices[i]);
            ++count;
        }
    }
    bt_ret_append(ret, ret_sz, "devices_done count=%d\\n", count);
}''',
    ),
    (
        "bt_write_pcm",
        '''static char* bt_dev_cmd(vdevice_t* dev, int from_pid, int argc, char** argv, void* p) {''',
        '''static int bt_write(vdevice_t* dev, int fd, int from_pid, fsinfo_t* node,
        const void* buf, int size, off_t offset, void* p) {
    (void)dev; (void)fd; (void)from_pid; (void)node; (void)offset; (void)p;
    return bt_a2dp_write_pcm(buf, size);
}

static char* bt_dev_cmd(vdevice_t* dev, int from_pid, int argc, char** argv, void* p) {''',
    ),
    (
        "bt_hid_live_includes_a2dp",
        '''    for (i = 0; i < MAX_LE_SESSIONS; ++i) {
        if (_les[i].le.state == LE_ST_READY && _les[i].le.handle_valid) {
            return true;
        }
    }
    return false;''',
        '''    for (i = 0; i < MAX_LE_SESSIONS; ++i) {
        if (_les[i].le.state == LE_ST_READY && _les[i].le.handle_valid) {
            return true;
        }
    }
    if (bt_a2dp_is_streaming()) {
        return true;
    }
    return false;''',
    ),
    (
        "bt_loop_a2dp_step",
        '''    /* L2CAP channel state machine (connect/config retries, timeouts,
       SET_PROTOCOL kick once both HID channels are open) */
    l2cap_step();''',
        '''    /* L2CAP channel state machine (connect/config retries, timeouts,
       SET_PROTOCOL kick once both HID channels are open) */
    l2cap_step();
    bt_deferred_cmds_step();
    bt_a2dp_step();''',
    ),
    (
        "register_bt_write_and_init_a2dp",
        '''    dev.read = bt_read;
    dev.loop_step = bt_loop;''',
        '''    bt_a2dp_init();
    dev.read = bt_read;
    dev.write = bt_write;
    dev.loop_step = bt_loop;''',
    ),
])

# 3. Patch btd_le.c:
#    - Disable controller duplicate filtering during LE active scan so
#      Synaptics SYN43436 delivers SCAN_RSP packets (Complete Local Name 0x09)
#      and live RSSI instead of suppressing them after ADV_IND.
#    - Upgrade shortened local name (0x08) to complete local name (0x09).
#    - Preserve UTF-8 device names (bytes >= 0x80).
#    - Route encrypted Classic audio sinks to bt_a2dp_start() instead of HID.
patch_file("btd_le.c", [
    (
        "le_include_a2dp",
        '#include "btd_int.h"\n',
        '#include "btd_int.h"\n#include "btd_a2dp.h"\n',
    ),
    (
        "le_parse_ad_utf8_and_complete_name",
        '''        if ((type == AD_TYPE_NAME_SHORT || type == AD_TYPE_NAME_COMPLETE) &&
                name != NULL && name_sz > 1 && name[0] == 0) {
            size_t copy = data_len >= name_sz ? name_sz - 1 : data_len;

            for (d = 0; d < copy; ++d) {
                unsigned char ch = ad[i + 2 + d];
                name[d] = isprint(ch) ? (char)ch : '.';
            }
            name[copy] = 0;
            bt_trim_name(name);
        }''',
        '''        if ((type == AD_TYPE_NAME_SHORT || type == AD_TYPE_NAME_COMPLETE) &&
                name != NULL && name_sz > 1 &&
                (name[0] == 0 || type == AD_TYPE_NAME_COMPLETE)) {
            size_t copy = data_len >= name_sz ? name_sz - 1 : data_len;

            for (d = 0; d < copy; ++d) {
                unsigned char ch = ad[i + 2 + d];
                name[d] = (ch >= 0x20 && ch != 0x7f) ? (char)ch : '.';
            }
            name[copy] = 0;
            bt_trim_name(name);
        }''',
    ),
    (
        "le_admit_upgrade_longer_name",
        '''    if (name[0] != 0 && dev->name[0] == 0) {
        strncpy(dev->name, name, sizeof(dev->name) - 1);
        dev->name[sizeof(dev->name) - 1] = 0;
        bt_trim_name(dev->name);
        updated = true;
    }''',
        '''    if (name[0] != 0 && (dev->name[0] == 0 || strlen(name) > strlen(dev->name))) {
        strncpy(dev->name, name, sizeof(dev->name) - 1);
        dev->name[sizeof(dev->name) - 1] = 0;
        bt_trim_name(dev->name);
        updated = true;
    }''',
    ),
    (
        "le_encrypt_starts_a2dp_for_audio",
        '''    dev = bt_find_device_by_handle(handle);
    if (dev != NULL && dev->hid_after_sec) {
        dev->hid_after_sec = false;
        if (!bt_hogp_blocks_classic(dev)) {
            bt_hid_start(handle, dev->addr);
        }
    }''',
        '''    dev = bt_find_device_by_handle(handle);
    if (dev != NULL && dev->hid_after_sec) {
        dev->hid_after_sec = false;
        if (bt_dev_is_audio_sink(dev)) {
            bt_a2dp_start(handle, dev->addr, true);
        }
        else if (!bt_hogp_blocks_classic(dev)) {
            bt_hid_start(handle, dev->addr);
        }
    }''',
    ),
    (
        "le_ext_scan_no_dup_filter",
        '''            if (bt_le_ext_scan_enable(true, true) == 0) {''',
        '''            if (bt_le_ext_scan_enable(true, false) == 0) {''',
    ),
    (
        "le_legacy_scan_no_dup_filter",
        '''    return bt_le_scan_enable(true, true);''',
        '''    return bt_le_scan_enable(true, false);''',
    ),
    (
        "le_scan_sync_stop_and_classic_slice",
        '''static bool bt_scan_enter_classic(uint64_t now) {
    if (bt_classic_inquiry_start(BT_CLASSIC_SCAN_SLICE_MS) != 0) {
        return false;
    }
    _scan_slice = BT_SCAN_SLICE_CLASSIC;
    _scan_slice_end_ms = now + BT_CLASSIC_SCAN_SLICE_MS;
    return true;
}''',
        '''static bool bt_le_hid_live(void);

/* Clean synchronous slice stop used on main-loop LE <-> Classic transitions so
   SYN43436 finishes stopping LE scan before HCI_Inquiry is issued (prevents
   Command Disallowed 0x0C from silently dropping classic discovery). */
static void bt_scan_slice_stop_sync(void) {
    if (_scan_slice == BT_SCAN_SLICE_LE && _le_scan_enabled) {
        if (_le_scan_extended) {
            (void)bt_le_ext_scan_enable(false, false);
        }
        else {
            (void)bt_le_scan_enable(false, false);
        }
        usleep(20000);
    }
    if (_scan_slice == BT_SCAN_SLICE_CLASSIC && _inquiry_running) {
        (void)bt_hci_command_sync(HCI_OGF_LINK_CTRL, HCI_OCF_INQUIRY_CANCEL,
                NULL, 0, 300);
        usleep(20000);
    }
    _inquiry_running = false;
    _le_scan_enabled = false;
}

static bool bt_scan_enter_classic(uint64_t now) {
    /* Use a 3.84s (3x1.28s) BR/EDR inquiry window when no BLE HID is live so
       AirPods Max / Sony / Bose headsets with longer inquiry-scan intervals are
       caught reliably; tighten to 2.56s while a BLE HID mouse/keyboard is live. */
    int slice_ms = bt_le_hid_live() ? 2560 : 3840;
    if (bt_classic_inquiry_start(slice_ms) != 0) {
        return false;
    }
    _scan_slice = BT_SCAN_SLICE_CLASSIC;
    _scan_slice_end_ms = now + (uint64_t)slice_ms;
    return true;
}''',
    ),
    (
        "le_manual_scan_allows_classic_inquiry",
        '''    bt_scan_slice_stop();
    /* Known BLE peripherals cannot be found by classic inquiry, so a background
       reconnect scan stays LE-only and cannot page-scan over a live HID link. A
       FIRST-TIME discovery window is different: a pad left in pairing mode
       re-pages classic forever, self-refreshing the window, and an LE-only lock
       would then starve classic BR/EDR inquiry indefinitely - so a second
       controller (an Xbox pad, discovered over classic) could never be found
       while the GameSir sits in pairing mode. While the window is open and no
       HID link is live, fall through to the alternating LE/classic slices below:
       the LE slices still admit the pad's appearance-964 identity (the admit
       gate keys on _le_autoconnect), and the classic slices keep every other
       device discoverable. Once a link IS live, stay LE-only so classic inquiry
       cannot contend with the streaming pad. */
    if (_le_autoconnect && !(bt_le_discovery_active() && !bt_hid_live())) {
        if (!bt_scan_enter_le(now)) {
            _scan_slice = BT_SCAN_SLICE_NONE;
            _scan_slice_end_ms = now;
        }
        return;
    }
    /* A manual scan while an LE link is streaming stays LE-only for the same
       starvation reason as the autoconnect lock above: a classic inquiry slice
       would freeze the live HOGP cursor for seconds. When only a classic HID
       link is live (bt_le_hid_live false), fall through to the alternating
       LE/classic slices so classic-only devices remain discoverable. */
    if (_scan_manual && bt_le_hid_live()) {
        if (!bt_scan_enter_le(now)) {
            _scan_slice = BT_SCAN_SLICE_NONE;
            _scan_slice_end_ms = now;
        }
        return;
    }
    want_le = _scan_slice == BT_SCAN_SLICE_NONE ? _le_supported
                                                : _scan_slice != BT_SCAN_SLICE_LE;''',
        '''    if (from_loop) {
        bt_scan_slice_stop_sync();
    } else {
        bt_scan_slice_stop();
    }
    /* Background LE reconnect scan stays LE-only; manual foreground scan
       ALWAYS alternates Classic BR/EDR Inquiry and LE Active Scan so Classic
       Audio headphones/speakers (e.g. AirPods Max) are discoverable even when
       a BLE keyboard or mouse is already connected. */
    if (_le_autoconnect && !(bt_le_discovery_active() && !bt_hid_live())) {
        if (!bt_scan_enter_le(now)) {
            _scan_slice = BT_SCAN_SLICE_NONE;
            _scan_slice_end_ms = now;
        }
        return;
    }
    if (_scan_slice == BT_SCAN_SLICE_NONE) {
        want_le = (_scan_manual && bt_le_hid_live()) ? false : _le_supported;
    } else {
        want_le = (_scan_slice != BT_SCAN_SLICE_LE);
    }''',
    ),
    (
        "le_scan_ipc_safe_defer_to_loop",
        '''    if (bt_hid_live() && !_le_autoconnect && !_scan_manual) {
        bt_scan_slice_stop();
        _scan_slice = BT_SCAN_SLICE_NONE;
        _scan_slice_end_ms = 0;
        _scanning = false;
        return;
    }

    /* the radio is only busy when every session slot is taken; with a free
       slot scanning may continue so a second LE device can be discovered */
    if (le_session_free() < 0) {
        return;
    }

    if (!_scanning) {
        _le_autoconnect = false;
        _scan_manual = false;
        return;
    }
    if (now >= _scan_total_end_ms) {
        bt_scan_slice_stop();
        _scan_slice = BT_SCAN_SLICE_NONE;
        _scan_slice_end_ms = 0;
        _scanning = false;
        _le_autoconnect = false;
        _scan_manual = false;
        bt_emit("scan_done status=0\\n");
        return;
    }''',
        '''    if (bt_hid_live() && !_le_autoconnect && !_scan_manual) {
        if (from_loop) {
            bt_scan_slice_stop_sync();
        } else {
            bt_scan_slice_stop();
        }
        _scan_slice = BT_SCAN_SLICE_NONE;
        _scan_slice_end_ms = 0;
        _scanning = false;
        return;
    }

    /* Honor deferred bt_stop_scan() BEFORE checking le_session_free(), so
       stopping a scan always releases the radio cleanly from bt_loop. */
    if (!_scanning) {
        if (from_loop && (_scan_slice != BT_SCAN_SLICE_NONE || _le_scan_enabled || _inquiry_running)) {
            bt_scan_slice_stop_sync();
            _scan_slice = BT_SCAN_SLICE_NONE;
            _scan_slice_end_ms = 0;
        }
        _le_autoconnect = false;
        _scan_manual = false;
        return;
    }

    /* the radio is only busy when every session slot is taken; with a free
       slot scanning may continue so a second LE device can be discovered */
    if (le_session_free() < 0) {
        return;
    }

    if (now >= _scan_total_end_ms) {
        if (from_loop) {
            bt_scan_slice_stop_sync();
        } else {
            bt_scan_slice_stop();
        }
        _scan_slice = BT_SCAN_SLICE_NONE;
        _scan_slice_end_ms = 0;
        _scanning = false;
        _le_autoconnect = false;
        _scan_manual = false;
        bt_emit("scan_done status=0\\n");
        return;
    }''',
    ),
    (
        "le_start_stop_scan_nonblocking_ipc_safe",
        '''    bt_scan_suspend();
    _scan_total_end_ms = kernel_tic_ms(0) + (uint64_t)seconds * 1000u;
    _scanning = true;
    /* only the background autoconnect/reconnect paths latch _le_autoconnect
       before arming a session, so its absence marks a user-initiated scan */
    _scan_manual = !_le_autoconnect;
    bt_le_step(false); /* enter the first slice right away; never run a
                          queued bring-up from here -- this can be reached
                          from the "scan" dev.cmd handler (interrupt ctx),
                          where a blocking bring-up would freeze xbt */

    if (_scan_slice == BT_SCAN_SLICE_NONE && le_session_free() >= 0 &&
            !_le_req_active) {
        _scanning = false;
        _scan_manual = false;
        return -1;
    }
    return 0;
}

int bt_stop_scan(void) {
    if (!_scanning) {
        return 0;
    }
    bt_scan_slice_stop();
    _scan_slice = BT_SCAN_SLICE_NONE;
    _scan_slice_end_ms = 0;
    _scan_total_end_ms = 0;
    _scanning = false;
    _le_autoconnect = false;
    _scan_manual = false;
    return 0;
}''',
        '''    if (le_session_free() < 0) {
        return -1;
    }

    /* Never invoke synchronous HCI / bt_poll_once from inside a dev.cmd IPC
       interrupt: arm the scan session here and let bt_loop's bt_le_step(true)
       cleanly stop any prior slice and enter the first slice (< 2ms). */
    _scan_total_end_ms = kernel_tic_ms(0) + (uint64_t)seconds * 1000u;
    _scanning = true;
    _scan_manual = !_le_autoconnect;
    _scan_slice_end_ms = 0;
    return 0;
}

void bt_scan_stop_now_sync(void) {
    if (_scan_slice != BT_SCAN_SLICE_NONE || _le_scan_enabled || _inquiry_running) {
        bt_scan_slice_stop_sync();
    }
    _scan_slice = BT_SCAN_SLICE_NONE;
    _scan_slice_end_ms = 0;
}

int bt_stop_scan(void) {
    _scanning = false;
    _le_autoconnect = false;
    _scan_manual = false;
    _scan_total_end_ms = 0;
    _scan_slice_end_ms = 0;
    return 0;
}''',
    ),
])

# 4. Patch btd_classic.c:
#    - Evict stale unbonded LE-only entries when MAX_BT_DEVICES is full so
#      Classic BR/EDR Inquiry results (AirPods Max, speakers) are never dropped.
#    - Preserve UTF-8 in remote name responses.
#    - Secure + bring up A2DP automatically for Classic Audio sinks (speakers/headphones).
#    - Record incoming peer CoD on inbound reconnects and clean up A2DP on disconnect.
patch_file("btd_classic.c", [
    (
        "classic_include_a2dp",
        '#include "btd_int.h"\n',
        '#include "btd_int.h"\n#include "btd_a2dp.h"\n',
    ),
    (
        "classic_inquiry_evict_le_and_upgrade_name",
        '''static void bt_handle_inquiry_result_common(
    const uint8_t* addr,
    uint8_t page_scan_rep_mode,
    uint32_t class_of_device,
    uint16_t clock_offset,
    int8_t rssi,
    const char* name) {
    bt_device_t* dev = bt_find_device(addr, true);

    if (dev == NULL) {
        return;
    }

    /* everything that arrives through an inquiry result is by definition
       reachable over BR/EDR, which is what keeps a dual-mode device from
       being sent down the LE bring-up path */
    dev->classic = true;
    dev->page_scan_rep_mode = page_scan_rep_mode;
    dev->class_of_device = class_of_device;
    dev->clock_offset = clock_offset;
    dev->rssi = rssi;
    /* an inquiry response is a live sighting: stamp it so the live-devices
       freshness test treats this peer as on the air, exactly like an LE
       advertising report does */
    dev->last_seen_ms = kernel_tic_ms(0);
    if (name != NULL && name[0] != 0) {
        strncpy(dev->name, name, sizeof(dev->name) - 1);
        dev->name[sizeof(dev->name) - 1] = 0;
        bt_trim_name(dev->name);
    }
    bt_emit_device_line("device", dev);
}''',
        '''static bt_device_t* bt_classic_alloc_device(const uint8_t* addr) {
    bt_device_t* dev = bt_find_device(addr, true);
    int pass;

    if (dev != NULL) {
        return dev;
    }
    /* All MAX_BT_DEVICES slots are occupied (typically by nearby BLE beacons):
       evict the oldest disconnected, unbonded LE-only entry so a Classic
       BR/EDR Inquiry result (e.g. AirPods Max / Bluetooth speaker) is never
       silently dropped. */
    for (pass = 0; pass < 3; ++pass) {
        bt_device_t* victim = NULL;
        uint64_t oldest = 0;
        int i;

        for (i = 0; i < MAX_BT_DEVICES; ++i) {
            bt_device_t* d = &_devices[i];
            if (!d->used || d->connected || d->has_link_key || d->has_ltk) {
                continue;
            }
            if (pass < 2 && (d->classic || !d->le)) {
                continue;
            }
            if (pass == 0 && d->name[0] != 0) {
                continue;
            }
            if (pass == 1 && d->adv_hid) {
                continue;
            }
            if (victim == NULL || d->last_seen_ms < oldest) {
                victim = d;
                oldest = d->last_seen_ms;
            }
        }
        if (victim != NULL) {
            memset(victim, 0, sizeof(*victim));
            victim->used = true;
            memcpy(victim->addr, addr, 6);
            victim->rssi = 127;
            return victim;
        }
    }
    return NULL;
}

static void bt_handle_inquiry_result_common(
    const uint8_t* addr,
    uint8_t page_scan_rep_mode,
    uint32_t class_of_device,
    uint16_t clock_offset,
    int8_t rssi,
    const char* name) {
    bt_device_t* dev = bt_classic_alloc_device(addr);

    if (dev == NULL) {
        return;
    }

    dev->classic = true;
    dev->page_scan_rep_mode = page_scan_rep_mode;
    if (class_of_device != 0) {
        dev->class_of_device = class_of_device;
    }
    dev->clock_offset = clock_offset;
    if (rssi != 127) {
        dev->rssi = rssi;
    }
    dev->last_seen_ms = kernel_tic_ms(0);
    if (name != NULL && name[0] != 0 &&
            (dev->name[0] == 0 || strlen(name) > strlen(dev->name))) {
        strncpy(dev->name, name, sizeof(dev->name) - 1);
        dev->name[sizeof(dev->name) - 1] = 0;
        bt_trim_name(dev->name);
    }
    bt_emit_device_line("device", dev);
}''',
    ),
    (
        "classic_rnr_utf8",
        '''        dev->name[i] = isprint(ch) ? (char)ch : '.';''',
        '''        dev->name[i] = (ch >= 0x20 && ch != 0x7f) ? (char)ch : '.';''',
    ),
    (
        "classic_conn_complete_audio_sink",
        '''        if ((bt_cod_is_hid_peripheral(dev->class_of_device) ||
                bt_cod_is_gamepad(dev->class_of_device)) &&
                !bt_hogp_blocks_classic(dev)) {''',
        '''        if ((bt_cod_is_hid_peripheral(dev->class_of_device) ||
                bt_cod_is_gamepad(dev->class_of_device) ||
                bt_dev_is_audio_sink(dev)) &&
                (bt_dev_is_audio_sink(dev) || !bt_hogp_blocks_classic(dev))) {''',
    ),
    (
        "classic_disconnect_a2dp",
        '''    /* Release all channel slots before the controller can reuse this handle. */
    l2cap_link_closed(handle);
    bt_le_link_closed(handle, payload[3]);''',
        '''    /* Release all channel slots before the controller can reuse this handle. */
    bt_a2dp_link_closed(handle);
    l2cap_link_closed(handle);
    bt_le_link_closed(handle, payload[3]);''',
    ),
    (
        "classic_auth_fallback_a2dp",
        '''                if (!bt_hogp_blocks_classic(dev)) {
                    bt_hid_start(handle, dev->addr);
                }''',
        '''                if (bt_dev_is_audio_sink(dev)) {
                    bt_a2dp_start(handle, dev->addr, true);
                }
                else if (!bt_hogp_blocks_classic(dev)) {
                    bt_hid_start(handle, dev->addr);
                }''',
    ),
    (
        "classic_conn_req_save_cod",
        '''    bt_emit("incoming_connect %s class=0x%02X%02X%02X link=%u\\n",
        addr, payload[8], payload[7], payload[6], payload[9]);''',
        '''    {
        bt_device_t* in_dev = bt_find_device(payload, true);
        uint32_t in_cod = (uint32_t)payload[6] | ((uint32_t)payload[7] << 8) | ((uint32_t)payload[8] << 16);
        if (in_dev != NULL && in_cod != 0 && in_dev->class_of_device == 0) {
            in_dev->class_of_device = in_cod;
        }
    }
    bt_emit("incoming_connect %s class=0x%02X%02X%02X link=%u\\n",
        addr, payload[8], payload[7], payload[6], payload[9]);''',
    ),
])

# 5. Patch btd_known.c:
#    - Preserve UTF-8 device names and prefer Complete Local Name (0x09) in EIR.
patch_file("btd_known.c", [
    (
        "known_sanitize_utf8",
        '''        if (!isprint((unsigned char)name[i])) {
            name[i] = '.';
        }''',
        '''        unsigned char ch = (unsigned char)name[i];
        if (ch < 0x20 || ch == 0x7f) {
            name[i] = '.';
        }''',
    ),
    (
        "eir_name_utf8_and_complete",
        '''        if (field_type == 0x08 || field_type == 0x09) {
            copy_len = field_len - 1;
            if (copy_len >= out_sz) {
                copy_len = out_sz - 1;
            }
            for (i = 0; i < copy_len; ++i) {
                unsigned char ch = eir[pos + 2 + i];
                out[i] = isprint(ch) ? (char)ch : '.';
            }
            out[copy_len] = 0;
            bt_trim_name(out);
            return;
        }''',
        '''        if ((field_type == 0x08 && out[0] == 0) || field_type == 0x09) {
            copy_len = field_len - 1;
            if (copy_len >= out_sz) {
                copy_len = out_sz - 1;
            }
            for (i = 0; i < copy_len; ++i) {
                unsigned char ch = eir[pos + 2 + i];
                out[i] = (ch >= 0x20 && ch != 0x7f) ? (char)ch : '.';
            }
            out[copy_len] = 0;
            bt_trim_name(out);
            if (field_type == 0x09) {
                return;
            }
        }''',
    ),
])

# 6. Patch btd_l2cap.c:
#    - Full HCI ACL fragmentation up to 1024-byte L2CAP PDUs using `_acl_pkt_len`.
#    - Remote MTU tracking via parallel `_l2_remote_mtu[]` array (zero ABI break).
#    - L2CAP_PSM_AVDTP (0x0019) outbound (`l2cap_chan_open_new`), inbound accept,
#      close cleanup, and data dispatch to `bt_a2dp_*`.
#    - SDP Service Record Handle 2: Bluetooth SIG A2DP 1.3 Audio Source (0x110A).
patch_file("btd_l2cap.c", [
    (
        "l2cap_include_a2dp",
        '#include "btd_int.h"\n',
        '#include "btd_int.h"\n#include "btd_a2dp.h"\n\nstatic uint16_t _l2_remote_mtu[MAX_L2CAP_CHANS];\n',
    ),
    (
        "l2cap_acl_fragmentation",
        '''static int bt_hci_send_acl(uint16_t handle, const uint8_t* data, size_t len) {
    uint8_t pkt[4 + 264];

    if (len > 260) {
        return -1;
    }
    pkt[0] = (uint8_t)(handle & 0xff);
    /* PB=0b10: first automatically-flushable packet of a new L2CAP PDU
       (our outbound PDUs always fit a single ACL packet) */
    pkt[1] = (uint8_t)(((handle >> 8) & 0x0f) | 0x20);
    pkt[2] = (uint8_t)(len & 0xff);
    pkt[3] = (uint8_t)(len >> 8);
    memcpy(pkt + 4, data, len);

    if (_acl_credits > 0) {
        --_acl_credits;
    }
    else {
        /* out of controller buffer credits: still push the packet (the
           uart's hardware flow control protects the transport) but say
           so - sustained credit exhaustion would mean lost reports */
        slog("bluetooth acl no_credits handle=0x%04x\\n", handle);
    }
    int ret = bt_hci_send_packet(HCI_PKT_ACL, pkt, 4 + len);
    return ret;
}''',
        '''static int bt_hci_send_acl(uint16_t handle, const uint8_t* data, size_t len) {
    uint8_t pkt[4 + 1024];
    size_t max_frag = (_acl_pkt_len >= 64u && _acl_pkt_len <= 1021u) ? _acl_pkt_len : 260u;
    size_t off = 0;

    if (len == 0 || len > 1028u) {
        return -1;
    }
    while (off < len) {
        size_t chunk = len - off;
        if (chunk > max_frag) chunk = max_frag;
        uint8_t pb = (off == 0) ? 0x20u : 0x10u; /* PB=0b10 start, 0b01 continuation */
        pkt[0] = (uint8_t)(handle & 0xff);
        pkt[1] = (uint8_t)(((handle >> 8) & 0x0f) | pb);
        pkt[2] = (uint8_t)(chunk & 0xff);
        pkt[3] = (uint8_t)(chunk >> 8);
        memcpy(pkt + 4, data + off, chunk);

        if (_acl_credits > 0) {
            --_acl_credits;
        } else {
            slog("bluetooth acl no_credits handle=0x%04x\\n", handle);
        }
        int ret = bt_hci_send_packet(HCI_PKT_ACL, pkt, 4 + chunk);
        if (ret != 0) {
            return ret;
        }
        off += chunk;
    }
    return 0;
}''',
    ),
    (
        "l2cap_send_pdu_1024",
        '''int l2cap_send_pdu(uint16_t handle, uint16_t cid,
        const uint8_t* payload, uint16_t payload_len) {
    uint8_t pdu[4 + 256];

    if (payload_len > 256) {
        return -1;
    }''',
        '''int l2cap_send_pdu(uint16_t handle, uint16_t cid,
        const uint8_t* payload, uint16_t payload_len) {
    uint8_t pdu[4 + 1024];

    if (payload_len > 1024) {
        return -1;
    }''',
    ),
    (
        "l2cap_open_new_and_mtu",
        '''void l2cap_chan_close(l2cap_chan_t* ch, bool send_req) {''',
        '''l2cap_chan_t* l2cap_chan_open_new(uint16_t handle, uint16_t psm) {
    l2cap_chan_t* ch = NULL;
    int i;
    for (i = 0; i < MAX_L2CAP_CHANS; ++i) {
        if (!_l2chans[i].used) {
            ch = &_l2chans[i];
            break;
        }
    }
    if (ch == NULL) {
        slog("bluetooth l2cap no_channel handle=0x%04x psm=0x%04x\\n", handle, psm);
        return NULL;
    }
    memset(ch, 0, sizeof(*ch));
    ch->used = true;
    ch->local_cid = l2cap_alloc_cid();
    ch->acl_handle = handle;
    ch->psm = psm;
    ch->state = L2CAP_STATE_CONN_REQ_SENT;
    ch->retries = 0;
    ch->retry_ms = kernel_tic_ms(0) + L2CAP_STEP_TIMEOUT_MS;
    _l2_remote_mtu[ch - _l2chans] = L2CAP_MTU_DEFAULT;
    l2cap_send_conn_req(ch);
    return ch;
}

uint16_t l2cap_chan_remote_mtu(const l2cap_chan_t* ch) {
    if (ch == NULL || ch < _l2chans || ch >= _l2chans + MAX_L2CAP_CHANS) {
        return L2CAP_MTU_DEFAULT;
    }
    uint16_t m = _l2_remote_mtu[ch - _l2chans];
    return m >= 48u ? m : L2CAP_MTU_DEFAULT;
}

void l2cap_chan_close(l2cap_chan_t* ch, bool send_req) {''',
    ),
    (
        "l2cap_close_a2dp_hook",
        '''    if (ch == NULL || !ch->used) {
        return;
    }
    h = bt_hid_by_handle(ch->acl_handle);''',
        '''    if (ch == NULL || !ch->used) {
        return;
    }
    if (ch->psm == L2CAP_PSM_AVDTP) {
        bt_a2dp_channel_closed(ch);
    }
    h = bt_hid_by_handle(ch->acl_handle);''',
    ),
    (
        "l2cap_mark_open_a2dp",
        '''    if (ch->psm == L2CAP_PSM_SDP) {
        if (ch->sdp_client) {
            sdp_client_send(ch);
            return;
        }
        ch->retry_ms = kernel_tic_ms(0) + SDP_IDLE_TIMEOUT_MS;
        return; /* SDP never owns or advances either HID channel. */
    }''',
        '''    if (ch->psm == L2CAP_PSM_SDP) {
        if (ch->sdp_client) {
            sdp_client_send(ch);
            return;
        }
        ch->retry_ms = kernel_tic_ms(0) + SDP_IDLE_TIMEOUT_MS;
        return; /* SDP never owns or advances either HID channel. */
    }
    if (ch->psm == L2CAP_PSM_AVDTP) {
        return; /* bt_a2dp_step() observes L2CAP_STATE_OPEN cleanly. */
    }''',
    ),
    (
        "l2cap_accept_avdtp_psm",
        '''    if (psm != L2CAP_PSM_SDP && psm != L2CAP_PSM_HID_CTRL &&
            psm != L2CAP_PSM_HID_INTR) {
        l2cap_send_conn_rsp(handle, id, 0, rcid, L2CAP_CONN_PSM_UNSUPPORTED);
        return;
    }''',
        '''    if (psm != L2CAP_PSM_SDP && psm != L2CAP_PSM_HID_CTRL &&
            psm != L2CAP_PSM_HID_INTR && psm != L2CAP_PSM_AVDTP) {
        l2cap_send_conn_rsp(handle, id, 0, rcid, L2CAP_CONN_PSM_UNSUPPORTED);
        return;
    }''',
    ),
    (
        "l2cap_avdtp_slot_check",
        '''    if (psm != L2CAP_PSM_SDP && bt_hid_by_handle(handle) == NULL &&
            bt_hid_slot_free() == NULL) {
        /* Both classic HID sessions are taken by other links; SDP stays
           independent and is never counted against them. */
        l2cap_send_conn_rsp(handle, id, 0, rcid, 0x0004);
        return;
    }''',
        '''    if (psm == L2CAP_PSM_AVDTP) {
        if (!bt_a2dp_can_accept_channel(handle)) {
            l2cap_send_conn_rsp(handle, id, 0, rcid, 0x0004);
            return;
        }
    }
    else if (psm != L2CAP_PSM_SDP && bt_hid_by_handle(handle) == NULL &&
            bt_hid_slot_free() == NULL) {
        /* Both classic HID sessions are taken by other links; SDP stays
           independent and is never counted against them. */
        l2cap_send_conn_rsp(handle, id, 0, rcid, 0x0004);
        return;
    }''',
    ),
    (
        "l2cap_avdtp_multi_channel_inbound",
        '''    ch = l2cap_find_any(handle, psm);
    if (psm == L2CAP_PSM_SDP && ch != NULL &&''',
        '''    ch = (psm == L2CAP_PSM_AVDTP) ? NULL : l2cap_find_any(handle, psm);
    if (psm == L2CAP_PSM_SDP && ch != NULL &&''',
    ),
    (
        "l2cap_avdtp_accept_dispatch",
        '''    if (psm != L2CAP_PSM_SDP) {
        bt_hid_accept(ch);
    }''',
        '''    _l2_remote_mtu[ch - _l2chans] = L2CAP_MTU_DEFAULT;
    if (psm == L2CAP_PSM_AVDTP) {
        bt_a2dp_accept_channel(ch);
    }
    else if (psm != L2CAP_PSM_SDP) {
        bt_hid_accept(ch);
    }''',
    ),
    (
        "l2cap_parse_remote_mtu",
        '''    {
        uint16_t flags = (uint16_t)data[2] | ((uint16_t)data[3] << 8);
        ch->conf_req_recv = (flags & 1) == 0;
        l2cap_send_conf_rsp(ch, id, flags & 1, L2CAP_CONF_SUCCESS);
    }''',
        '''    {
        uint16_t flags = (uint16_t)data[2] | ((uint16_t)data[3] << 8);
        size_t opos = 4;
        while (opos + 2 <= len) {
            uint8_t otype = data[opos] & 0x7fu;
            uint8_t olen = data[opos + 1];
            if (opos + 2 + olen > len) break;
            if (otype == 0x01u && olen == 2u) {
                uint16_t rmtu = (uint16_t)data[opos + 2] | ((uint16_t)data[opos + 3] << 8);
                if (rmtu >= 48u) {
                    _l2_remote_mtu[ch - _l2chans] = rmtu;
                }
            }
            opos += 2 + olen;
        }
        ch->conf_req_recv = (flags & 1) == 0;
        l2cap_send_conf_rsp(ch, id, flags & 1, L2CAP_CONF_SUCCESS);
    }''',
    ),
    (
        "sdp_a2dp_audio_source_record",
        '''static const sdp_record_t _sdp_records[] = {
    {0, 0x1000, _sdp_server_attrs, sizeof(_sdp_server_attrs)},
    {1, 0x1200, _sdp_did_attrs, sizeof(_sdp_did_attrs)}
};''',
        '''/* A2DP 1.3 Audio Source (UUID 0x110A) so Bluetooth speakers & headphones
   (AirPods, Sony, Bose, JBL, Edifier, etc.) recognize us as an A2DP Source. */
static const uint8_t _sdp_a2dp_src_attrs[] = {
    0x09, 0x00, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x02, /* record handle 2 */
    0x09, 0x00, 0x01, 0x35, 0x03, 0x19, 0x11, 0x0a, /* ServiceClassIDList: AudioSource (0x110A) */
    0x09, 0x00, 0x04, 0x35, 0x10,                   /* ProtocolDescriptorList */
        0x35, 0x06, 0x19, 0x01, 0x00, 0x09, 0x00, 0x19, /* L2CAP PSM=AVDTP (0x0019) */
        0x35, 0x06, 0x19, 0x00, 0x19, 0x09, 0x01, 0x03, /* AVDTP v1.3 */
    0x09, 0x00, 0x05, 0x35, 0x03, 0x19, 0x10, 0x02, /* BrowseGroupList: PublicBrowseRoot */
    0x09, 0x00, 0x09, 0x35, 0x08,                   /* BluetoothProfileDescriptorList */
        0x35, 0x06, 0x19, 0x11, 0x0d, 0x09, 0x01, 0x03, /* A2DP (0x110D) v1.3 */
    0x09, 0x03, 0x11, 0x09, 0x00, 0x01              /* SupportedFeatures: Player */
};

static const sdp_record_t _sdp_records[] = {
    {0, 0x1000, _sdp_server_attrs, sizeof(_sdp_server_attrs)},
    {1, 0x1200, _sdp_did_attrs, sizeof(_sdp_did_attrs)},
    {2, 0x110a, _sdp_a2dp_src_attrs, sizeof(_sdp_a2dp_src_attrs)}
};''',
    ),
    (
        "sdp_match_a2dp_uuids",
        '''static bool sdp_record_matches(const sdp_record_t* rec, const sdp_pattern_t* pat) {
    unsigned i;

    for (i = 0; i < pat->count; ++i) {
        if (pat->uuids[i] != rec->class_uuid) return false;
    }
    return true;
}''',
        '''static bool sdp_record_matches(const sdp_record_t* rec, const sdp_pattern_t* pat) {
    unsigned i;

    for (i = 0; i < pat->count; ++i) {
        uint32_t u = pat->uuids[i];
        if (u == rec->class_uuid) continue;
        if (rec->class_uuid == 0x110au &&
                (u == 0x110du || u == 0x0019u || u == 0x0100u || u == 0x1002u)) {
            continue;
        }
        return false;
    }
    return true;
}''',
    ),
    (
        "l2cap_chan_data_avdtp",
        '''    bt_hid_chan_t* h = bt_hid_by_handle(ch->acl_handle);
    if (ch->psm == L2CAP_PSM_HID_CTRL) {''',
        '''    if (ch->psm == L2CAP_PSM_AVDTP) {
        bt_a2dp_on_data(ch, payload, len);
        return;
    }
    bt_hid_chan_t* h = bt_hid_by_handle(ch->acl_handle);
    if (ch->psm == L2CAP_PSM_HID_CTRL) {''',
    ),
])
PY

COMMON_CFLAGS=(
    -O2 -fno-builtin -fno-strict-aliasing -Wall -Wextra
    -march=armv8-a -mgeneral-regs-only
    -I "${EWOKOS_SDK}/include"
    -I "${EWOKOS_DIR}/system/gui/libs/bt/include"
    -I "${EWOKOS_DIR}/system/gui/libs/hid/include"
    -I "${UPSTREAM_BSP_SRC}"
    -I "${WORK_DIR}"
    -I "${UPSTREAM_BTD}"
)

echo "[btd] compiling patched btd + A2DP 1.3 / SBC / 921.6k PL011"
"${CC}" "${COMMON_CFLAGS[@]}" -c "${WORK_DIR}/btd.c" -o "${WORK_DIR}/btd.o"
"${CC}" "${COMMON_CFLAGS[@]}" -c "${WORK_DIR}/btd_le.c" -o "${WORK_DIR}/btd_le.o"
"${CC}" "${COMMON_CFLAGS[@]}" -c "${WORK_DIR}/btd_classic.c" -o "${WORK_DIR}/btd_classic.o"
"${CC}" "${COMMON_CFLAGS[@]}" -c "${WORK_DIR}/btd_known.c" -o "${WORK_DIR}/btd_known.o"
"${CC}" "${COMMON_CFLAGS[@]}" -c "${WORK_DIR}/btd_l2cap.c" -o "${WORK_DIR}/btd_l2cap.o"
"${CC}" "${COMMON_CFLAGS[@]}" -c "${WORK_DIR}/btd_sbc.c" -o "${WORK_DIR}/btd_sbc.o"
"${CC}" "${COMMON_CFLAGS[@]}" -c "${WORK_DIR}/btd_a2dp.c" -o "${WORK_DIR}/btd_a2dp.o"
"${CC}" "${COMMON_CFLAGS[@]}" -c "${WORK_DIR}/bsp_bt.c" -o "${WORK_DIR}/bsp_bt.o"

EXTRA_BTD_OBJS=()
for obj in "${UPSTREAM_BTD_OBJ}"/*.o; do
    base="$(basename "$obj")"
    case "${base}" in
        btd.o|btd_le.o|btd_classic.o|btd_known.o|btd_l2cap.o) continue ;;
    esac
    EXTRA_BTD_OBJS+=("$obj")
done

echo "[btd] linking ${OUT_BIN}"
"${LD}" -Ttext=100 \
    "${WORK_DIR}/btd.o" \
    "${WORK_DIR}/btd_le.o" \
    "${WORK_DIR}/btd_classic.o" \
    "${WORK_DIR}/btd_known.o" \
    "${WORK_DIR}/btd_l2cap.o" \
    "${WORK_DIR}/btd_sbc.o" \
    "${WORK_DIR}/btd_a2dp.o" \
    "${WORK_DIR}/bsp_bt.o" \
    "${EXTRA_BTD_OBJS[@]}" \
    -o "${OUT_BIN}" \
    -L "${EWOKOS_SDK}/lib" \
    -lbsp -lvideocore -larch_bcm283x -lhid \
    --start-group -lewoksys -lc -lgloss -lopenlibm --end-group

ls -lh "${OUT_BIN}"
