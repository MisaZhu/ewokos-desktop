#!/usr/bin/env bash
# Build a board-local patched /drivers/raspix/btd for Raspberry Pi Zero 2 W
# WITHOUT modifying upstream EwokOS sources ($(EWOKOS_DIR)).
#
# Why this patch is required on Raspberry Pi Zero 2 W (model 0x12):
#   1. Upstream raspix `board.c` maps Zero 2 W (model 0x12) to BCM283X_BT_43430,
#      causing `bsp_bt_firmware()` to flash Broadcom's `BCM43430A1.hcd` onto
#      Zero 2 W's Synaptics SYN43436/SYN43430 combo silicon. After Launch_RAM,
#      the wrong patchram immediately wedges the BT core (`post_fw_reset_failed`,
#      CTS=0). Official Raspberry Pi OS (`RPi-Distro/bluez-firmware`) pairs Zero
#      2 W with `synaptics/SYN43430A1.hcd` or `synaptics/SYN43430B0.hcd`.
#   2. On Raspberry Pi Zero 2 W, BT_ON / bt-shutdown is routed to SoC GPIO 42
#      (`bcm2710-rpi-zero-2-w.dts`: `shutdown-gpios = <&gpio 42 GPIO_ACTIVE_HIGH>`),
#      not the Pi 3B expander GPIO 0. Driving SoC GPIO 42 during
#      `bt_release_bt_shutdown()` and `bsp_bt_power_off()` ensures clean cold
#      bring-up and recovery without disturbing Wi-Fi.
#   3. Right after pre-firmware `HCI_Reset`, query `HCI_Read_Local_Name`
#      (OGF=0x03 OCF=0x0014) to detect B0 vs A1 silicon automatically and select
#      the matching official Synaptics `.hcd` firmware.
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
FW_DIR="boards/raspi-zero2w/bt_firmware"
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
cp "${UPSTREAM_BTD}/btd_int.h" "${WORK_DIR}/btd_int.h"
cp "${UPSTREAM_BSP_BT}" "${WORK_DIR}/bsp_bt.c"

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
#    - Drive SoC GPIO 45 (BT_ON on Pi Zero 2 W) in addition to expander GPIO 0.
#    - Add runtime selector `bsp_bt_select_zero2w_fw(const char* local_name)`
#      called by btd.c after pre-firmware HCI_Reset.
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

# 2. Patch btd.c: query HCI_Read_Local_Name (0x03/0x0014) after pre-fw reset
#    so Zero 2 W picks SYN43430B0 vs SYN43430A1 accurately (and toggles on retry).
patch_file("btd.c", [
    (
        "decl_zero2w_selector",
        'static int bt_driver_init(void) {',
        'extern void bsp_bt_select_zero2w_fw(const char* local_name, int attempt);\n'
        'static int _zero2w_fw_attempt = 0;\n'
        '\n'
        'static int bt_driver_init(void) {',
    ),
    (
        "probe_local_name",
        '''    usleep(100000); /* Broadcom reset-completion settling time */

    ret = bt_load_firmware();''',
        '''    usleep(100000); /* Broadcom reset-completion settling time */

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
)

echo "[btd] compiling patched btd.c & bsp_bt.c (Synaptics SYN43430B0/A1 + GPIO 42)"
"${CC}" "${COMMON_CFLAGS[@]}" -c "${WORK_DIR}/btd.c" -o "${WORK_DIR}/btd.o"
"${CC}" "${COMMON_CFLAGS[@]}" -c "${WORK_DIR}/bsp_bt.c" -o "${WORK_DIR}/bsp_bt.o"

EXTRA_BTD_OBJS=()
for obj in "${UPSTREAM_BTD_OBJ}"/*.o; do
    [ "$(basename "$obj")" = "btd.o" ] && continue
    EXTRA_BTD_OBJS+=("$obj")
done

echo "[btd] linking ${OUT_BIN}"
"${LD}" -Ttext=100 \
    "${WORK_DIR}/btd.o" \
    "${WORK_DIR}/bsp_bt.o" \
    "${EXTRA_BTD_OBJS[@]}" \
    -o "${OUT_BIN}" \
    -L "${EWOKOS_SDK}/lib" \
    -lbsp -lvideocore -larch_bcm283x -lhid \
    --start-group -lewoksys -lc -lgloss -lopenlibm --end-group

ls -lh "${OUT_BIN}"
