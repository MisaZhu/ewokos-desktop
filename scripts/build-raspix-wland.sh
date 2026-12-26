#!/usr/bin/env bash
# Build a board-local patched /drivers/raspix/wland for Raspberry Pi Zero 2 W
# WITHOUT modifying upstream EwokOS sources ($(EWOKOS_DIR)).
#
# Patches applied to a temporary copy in $(EWOK_OUT)/wland-src:
#   1. brcm/brcm.c:
#      - Fix brcmf_chip_sr_capable() for BCM43430/43436/CYW43439 (0xa9a6):
#        read PMU sr_control1 (0x508) instead of chipcontrol_addr=3, matching
#        upstream Linux brcmfmac/chip.c.
#      - Re-evaluate shaddr inside brcmf_sdio_wait_fw_ready() after ARM boots,
#        validate shared pointer alignment & RAM bounds, and probe the
#        alternate SR/non-SR shaddr when HMB_DATA_FWREADY is already asserted.
#      - On Pi Zero 2 W, also drive SoC GPIO 41 (WL_REG_ON) in
#        brcmf_wlan_reg_on() so platform resets actually power-cycle the chip.
#   2. brcm/firmware.c:
#      - Replace unsupported Linux "%pM" format specifiers in NVRAM macaddr /
#        il0macaddr generation and logs with "%02x:%02x:%02x:%02x:%02x:%02x".
#   3. brcm/command.c:
#      - Keep preinit going if firmware rejects country="CN" (fall back to
#        NVRAM/CLM default) and fix "%pM" in cur_etheraddr logs.
set -euo pipefail

: "${EWOKOS_DIR:?EWOKOS_DIR must be set}"
: "${EWOKOS_SDK:?EWOKOS_SDK must be set}"
: "${EWOK_OUT:?EWOK_OUT must be set}"

CC="${EWOK_CC:-aarch64-none-elf-gcc}"
LD="${EWOK_LD:-aarch64-none-elf-ld}"

UPSTREAM_WLAN="${EWOKOS_DIR}/hardwares/raspix/system/drivers/wlan"
UPSTREAM_OBJ="${UPSTREAM_WLAN}/aarch64"
WORK_DIR="${EWOK_OUT}/wland-src"
OUT_BIN="${EWOK_OUT}/wland"

if [ ! -d "${UPSTREAM_OBJ}" ]; then
    echo "ERROR: upstream raspix wland objects missing: ${UPSTREAM_OBJ}" >&2
    echo "Run 'make BOARD=raspi-zero2w ewokos-base' first." >&2
    exit 1
fi

rm -rf "${WORK_DIR}"
mkdir -p "${WORK_DIR}/brcm"
cp "${UPSTREAM_WLAN}/brcm/brcm.c" "${WORK_DIR}/brcm/brcm.c"
cp "${UPSTREAM_WLAN}/brcm/firmware.c" "${WORK_DIR}/brcm/firmware.c"
cp "${UPSTREAM_WLAN}/brcm/command.c" "${WORK_DIR}/brcm/command.c"

python3 - "${WORK_DIR}" <<'PY'
import os, sys

work = sys.argv[1]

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

# 1. Patch brcm/brcm.c
patch_file("brcm/brcm.c", [
    (
        "includes",
        '#include <arch/bcm283x/mailbox.h>\n',
        '#include <sysinfo.h>\n'
        '#include <ewoksys/syscall.h>\n'
        '#include <arch/bcm283x/mailbox.h>\n'
        '#include <arch/bcm283x/gpio.h>\n',
    ),
    (
        "wl_reg_on_pi2w",
        '''static void brcmf_wlan_reg_on(bool on)
{
    /* WL_REG_ON is a firmware-owned GPIO; the same line main.c pulses
     * for the first boot. */
    bcm283x_mailbox_gpio_config(1, true, on);
}''',
        '''static bool brcmf_is_pi_zero_2w(void)
{
    static int cached = -1;
    if (cached < 0) {
        sys_info_t si;
        memset(&si, 0, sizeof(si));
        syscall1(SYS_GET_SYS_INFO, (ewokos_addr_t)&si);
        cached = (strstr(si.machine, "pi2w") != NULL) ? 1 : 0;
    }
    return cached != 0;
}

static void brcmf_wlan_reg_on(bool on)
{
    /* WL_REG_ON is a firmware-owned mailbox GPIO on Pi 3B/3B+/4 and SoC
     * GPIO 41 on Pi Zero 2 W (bcm2710-rpi-zero-2-w.dts). Drive both on pi2w. */
    bcm283x_mailbox_gpio_config(1, true, on);
    if (brcmf_is_pi_zero_2w()) {
        bcm283x_gpio_config(41, GPIO_FUNC_OUTPUT);
        bcm283x_gpio_write(41, on ? 1 : 0);
    }
}''',
    ),
    (
        "rsn_group_cipher_helper",
        '''static bool brcmf_find_best_scan_cache_locked(const char *ssid, uint32_t *match_idx)
{
    bool found = false;
    int best_rssi = -32768;

    if (!bus || !ssid || ssid[0] == '\\0' || !match_idx)
        return false;

    for (uint32_t i = 0; i < bus->scan_count; i++) {
        if (strcmp(bus->scan_cache[i].ssid, ssid) != 0)
            continue;
        if (!found || bus->scan_cache[i].rssi > best_rssi) {
            *match_idx = i;
            best_rssi = bus->scan_cache[i].rssi;
            found = true;
        }
    }
    return found;
}''',
        '''static uint8_t brcm_scan_rsn_group[BRCMF_SCAN_CACHE_MAX];

static uint8_t brcmf_extract_rsn_group_cipher(const struct brcmf_bss_info_le *info)
{
    uint16_t ie_offset;
    uint32_t ie_length, info_length;
    const uint8_t *pos, *end;

    if (!info)
        return 0;
    ie_offset = le16_to_cpu(info->ie_offset);
    ie_length = le32_to_cpu(info->ie_length);
    info_length = le32_to_cpu(info->length);
    if (ie_length == 0 || ie_offset >= info_length ||
        (uint32_t)ie_offset + ie_length > info_length)
        return 0;

    pos = ((const uint8_t *)info) + ie_offset;
    end = pos + ie_length;
    while ((pos + 2) <= end) {
        uint8_t id = pos[0];
        uint8_t len = pos[1];
        pos += 2;
        if ((pos + len) > end)
            break;
        /* RSN IE (0x30): version(2) + group_cipher_suite(OUI 00:0f:ac + type) */
        if (id == WLAN_EID_RSN && len >= 6 &&
            pos[2] == 0x00 && pos[3] == 0x0f && pos[4] == 0xac) {
            return pos[5];
        }
        pos += len;
    }
    return 0;
}

static bool brcmf_find_best_scan_cache_locked(const char *ssid, uint32_t *match_idx)
{
    bool found = false;
    int best_rssi = -32768;

    if (!bus || !ssid || ssid[0] == '\\0' || !match_idx)
        return false;

    for (uint32_t i = 0; i < bus->scan_count; i++) {
        if (strcmp(bus->scan_cache[i].ssid, ssid) != 0)
            continue;
        if (!found || bus->scan_cache[i].rssi > best_rssi) {
            *match_idx = i;
            best_rssi = bus->scan_cache[i].rssi;
            found = true;
        }
    }
    return found;
}

void brcm_lookup_rsn_ciphers(const char *ssid, uint8_t *group_cipher, uint8_t *pairwise_cipher)
{
    uint8_t grp = 0x04; /* default AES-CCMP */
    uint8_t pws = 0x04; /* default AES-CCMP */
    uint32_t idx = 0;

    if (bus && ssid && ssid[0] != '\\0') {
        pthread_mutex_lock(&brcm_ctrl_mutex);
        if (brcmf_find_best_scan_cache_locked(ssid, &idx) && idx < BRCMF_SCAN_CACHE_MAX) {
            const char *c = bus->scan_cache[idx].cipher;
            if (brcm_scan_rsn_group[idx] == 0x02 || brcm_scan_rsn_group[idx] == 0x04) {
                grp = brcm_scan_rsn_group[idx];
            } else if (strstr(c, "tkip") != NULL) {
                grp = 0x02;
            }
            if (strstr(c, "ccmp") != NULL) {
                pws = 0x04;
            } else if (strstr(c, "tkip") != NULL) {
                pws = 0x02;
            }
        }
        pthread_mutex_unlock(&brcm_ctrl_mutex);
    }

    if (group_cipher) *group_cipher = grp;
    if (pairwise_cipher) *pairwise_cipher = pws;
}''',
    ),
    (
        "rsn_group_cipher_store",
        '''    memset(&bus->scan_cache[slot], 0, sizeof(bus->scan_cache[slot]));''',
        '''    memset(&bus->scan_cache[slot], 0, sizeof(bus->scan_cache[slot]));
    brcm_scan_rsn_group[slot] = brcmf_extract_rsn_group_cipher(info);''',
    ),
    (
        "sr_capable_and_wait_fw_ready",
        '''static inline bool brcmf_sdio_valid_shared_address(uint32_t addr)
{
    return !(addr == 0 || ((~addr >> 16) & 0xffff) == (addr & 0xffff));
}

static bool brcmf_chip_sr_capable(){
    uint32_t pmu_cc3_mask = BIT(2);
    struct brcmf_core *pmu =  brcmf_chip_get_pmu();
    uint32_t addr = CORE_CC_REG(pmu->base, chipcontrol_addr);
    brcmf_sdiod_writel(addr, 3, NULL);
    addr = CORE_CC_REG(pmu->base, chipcontrol_data);
    uint32_t reg = brcmf_sdiod_readl(addr, NULL);
    return (reg & pmu_cc3_mask) != 0;
}

static bool brcmf_sdio_shared_addr_ready(uint32_t *addr)
{
    uint32_t shaddr;
    uint32_t addr_le = 0;
    int rv;

    if (!bus || !bus->ci || !addr)
        return false;

    shaddr = bus->ci->rambase + bus->ci->ramsize - 4;
    if (!bus->ci->rambase && brcmf_chip_sr_capable())
        shaddr -= bus->ci->srsize;

    rv = brcmf_sdiod_ramrw(false, shaddr, (uint8_t *)&addr_le, 4);
    if (rv < 0)
        return false;

    *addr = le32_to_cpu(addr_le);
    return brcmf_sdio_valid_shared_address(*addr);
}

static int brcmf_sdio_readshared(struct sdpcm_shared *sh)
{
    uint32_t addr = 0;
    int rv;
    uint32_t shaddr = 0;
    struct sdpcm_shared_le sh_le;
    uint32_t addr_le;

    /*
     * Read last word in socram to determine
     * address of sdpcm_shared structure
     */
    shaddr = bus->ci->rambase + bus->ci->ramsize - 4;
    if (!bus->ci->rambase && brcmf_chip_sr_capable(bus->ci))
        shaddr -= bus->ci->srsize;
    rv = brcmf_sdiod_ramrw(false, shaddr, (uint8_t *)&addr_le, 4);
    if (rv < 0)
        goto fail;

    /*
     * Check if addr is valid.
     * NVRAM length at the end of memory should have been overwritten.
     */
    addr = le32_to_cpu(addr_le);
    if (!brcmf_sdio_valid_shared_address(addr)) {
        brcm_log("invalid sdpcm_shared address 0x%08X\\n", addr);
        rv = -EINVAL;
        goto fail;
    }

    /* Read hndrte_shared structure */
    rv = brcmf_sdiod_ramrw(false, addr, (uint8_t *)&sh_le, sizeof(struct sdpcm_shared_le));
    if (rv < 0)
        goto fail;

    /* Endianness */
    sh->flags = le32_to_cpu(sh_le.flags);
    sh->trap_addr = le32_to_cpu(sh_le.trap_addr);
    sh->assert_exp_addr = le32_to_cpu(sh_le.assert_exp_addr);
    sh->assert_file_addr = le32_to_cpu(sh_le.assert_file_addr);
    sh->assert_line = le32_to_cpu(sh_le.assert_line);
    sh->console_addr = le32_to_cpu(sh_le.console_addr);
    sh->msgtrace_addr = le32_to_cpu(sh_le.msgtrace_addr);

    if ((sh->flags & SDPCM_SHARED_VERSION_MASK) > SDPCM_SHARED_VERSION) {
        brcm_log("sdpcm shared version unsupported: dhd %d dongle %d\\n",
              SDPCM_SHARED_VERSION,
              sh->flags & SDPCM_SHARED_VERSION_MASK);
        return -EPROTO;
    }
    return 0;

fail:
    brcm_log("unable to obtain sdpcm_shared info: rv=%d (addr=0x%x)\\n",
          rv, addr);
    return rv;
}

static int brcmf_sdio_checkdied(void)
{
    int error;
    struct sdpcm_shared sh;

    error = brcmf_sdio_readshared(&sh);

    if (error < 0)
        return error;

    if ((sh.flags & SDPCM_SHARED_ASSERT_BUILT) == 0)
        brcm_log("firmware not built with -assert\\n");
    else if (sh.flags & SDPCM_SHARED_ASSERT)
        brcm_log("assertion in dongle\\n");

    if (sh.flags & SDPCM_SHARED_TRAP) {
        brcm_log("firmware trap in dongle\\n");
        //brcmf_sdio_trap_info(NULL, bus, &sh);
    }

    return 0;
}

static int brcmf_sdio_wait_fw_ready(struct sdpcm_shared *sh)
{
    struct brcmf_core *core = bus->sdio_core;
    uint32_t shaddr;
    uint32_t addr_le = 0;
    uint32_t addr = 0;
    uint32_t hmb_data = 0;
    int attempt;
    int err = 0;

    shaddr = bus->ci->rambase + bus->ci->ramsize - 4;
    if (!bus->ci->rambase && brcmf_chip_sr_capable())
        shaddr -= bus->ci->srsize;

    memset(sh, 0, sizeof(*sh));

    for (attempt = 0; attempt < 40; attempt++) {
        hmb_data = brcmf_sdiod_readl(core->base + SD_REG(tohostmailboxdata), &err);
        if (!err && (hmb_data & (HMB_DATA_DEVREADY | HMB_DATA_FWREADY))) {
            brcmf_sdiod_writel(core->base + SD_REG(tosbmailbox), SMB_INT_ACK, &err);
        }

        err = brcmf_sdiod_ramrw(false, shaddr, (uint8_t *)&addr_le, 4);
        if (!err) {
            addr = le32_to_cpu(addr_le);
            if (brcmf_sdio_valid_shared_address(addr)) {
                err = brcmf_sdio_readshared(sh);
                if (!err)
                    return 0;
            }
        }

        usleep(50000);
    }

    brcm_log("firmware ready timeout: hmb=0x%08x shared=0x%08x err=%d\\n",
          hmb_data, addr, err);
    return err ? err : -ETIMEDOUT;
}''',
        '''static uint32_t brcm_detected_shaddr = 0;

static inline bool brcmf_sdio_valid_shared_address(uint32_t addr)
{
    if (addr == 0 || (addr & 3u) != 0 || ((~addr >> 16) & 0xffff) == (addr & 0xffff))
        return false;
    if (bus && bus->ci && bus->ci->ramsize > 0) {
        if (addr < bus->ci->rambase ||
            addr >= bus->ci->rambase + bus->ci->ramsize)
            return false;
    }
    return true;
}

static bool brcmf_chip_sr_capable(void){
    struct brcmf_core *pmu = brcmf_chip_get_pmu();
    uint32_t addr, reg;

    if (!bus || !bus->ci || !pmu)
        return false;

    /* Match upstream Linux brcmfmac/chip.c: BCM43430/43436/CYW43439 expose
     * save-restore status via PMU sr_control1 (0x508), not chipcontrol 3. */
    if (bus->ci->chip == BRCM_CC_43430_CHIP_ID ||
        bus->ci->chip == CY_CC_43439_CHIP_ID) {
        addr = CORE_CC_REG(pmu->base, sr_control1);
        reg = brcmf_sdiod_readl(addr, NULL);
        return reg != 0;
    }

    {
        uint32_t pmu_cc3_mask = BIT(2);
        addr = CORE_CC_REG(pmu->base, chipcontrol_addr);
        brcmf_sdiod_writel(addr, 3, NULL);
        addr = CORE_CC_REG(pmu->base, chipcontrol_data);
        reg = brcmf_sdiod_readl(addr, NULL);
        return (reg & pmu_cc3_mask) != 0;
    }
}

static uint32_t brcmf_sdio_current_shaddr(void)
{
    uint32_t shaddr;
    if (brcm_detected_shaddr != 0)
        return brcm_detected_shaddr;
    shaddr = bus->ci->rambase + bus->ci->ramsize - 4;
    if (!bus->ci->rambase && brcmf_chip_sr_capable())
        shaddr -= bus->ci->srsize;
    return shaddr;
}

static bool brcmf_sdio_shared_addr_ready(uint32_t *addr)
{
    uint32_t shaddr;
    uint32_t addr_le = 0;
    int rv;

    if (!bus || !bus->ci || !addr)
        return false;

    shaddr = brcmf_sdio_current_shaddr();
    rv = brcmf_sdiod_ramrw(false, shaddr, (uint8_t *)&addr_le, 4);
    if (rv < 0)
        return false;

    *addr = le32_to_cpu(addr_le);
    return brcmf_sdio_valid_shared_address(*addr);
}

static int brcmf_sdio_readshared_at(uint32_t shaddr, struct sdpcm_shared *sh)
{
    uint32_t addr = 0;
    int rv;
    struct sdpcm_shared_le sh_le;
    uint32_t addr_le = 0;

    rv = brcmf_sdiod_ramrw(false, shaddr, (uint8_t *)&addr_le, 4);
    if (rv < 0)
        goto fail;

    addr = le32_to_cpu(addr_le);
    if (!brcmf_sdio_valid_shared_address(addr)) {
        brcm_log("invalid sdpcm_shared address 0x%08X at shaddr=0x%08X\\n", addr, shaddr);
        rv = -EINVAL;
        goto fail;
    }

    rv = brcmf_sdiod_ramrw(false, addr, (uint8_t *)&sh_le, sizeof(struct sdpcm_shared_le));
    if (rv < 0)
        goto fail;

    sh->flags = le32_to_cpu(sh_le.flags);
    sh->trap_addr = le32_to_cpu(sh_le.trap_addr);
    sh->assert_exp_addr = le32_to_cpu(sh_le.assert_exp_addr);
    sh->assert_file_addr = le32_to_cpu(sh_le.assert_file_addr);
    sh->assert_line = le32_to_cpu(sh_le.assert_line);
    sh->console_addr = le32_to_cpu(sh_le.console_addr);
    sh->msgtrace_addr = le32_to_cpu(sh_le.msgtrace_addr);

    if ((sh->flags & SDPCM_SHARED_VERSION_MASK) > SDPCM_SHARED_VERSION) {
        brcm_log("sdpcm shared version unsupported: dhd %d dongle %d\\n",
              SDPCM_SHARED_VERSION,
              sh->flags & SDPCM_SHARED_VERSION_MASK);
        return -EPROTO;
    }
    return 0;

fail:
    brcm_log("unable to obtain sdpcm_shared info: rv=%d (addr=0x%x shaddr=0x%x)\\n",
          rv, addr, shaddr);
    return rv;
}

static int brcmf_sdio_readshared(struct sdpcm_shared *sh)
{
    return brcmf_sdio_readshared_at(brcmf_sdio_current_shaddr(), sh);
}

static int brcmf_sdio_checkdied(void)
{
    int error;
    struct sdpcm_shared sh;

    error = brcmf_sdio_readshared(&sh);

    if (error < 0)
        return error;

    if ((sh.flags & SDPCM_SHARED_ASSERT_BUILT) == 0)
        brcm_log("firmware not built with -assert\\n");
    else if (sh.flags & SDPCM_SHARED_ASSERT)
        brcm_log("assertion in dongle\\n");

    if (sh.flags & SDPCM_SHARED_TRAP) {
        brcm_log("firmware trap in dongle\\n");
        //brcmf_sdio_trap_info(NULL, bus, &sh);
    }

    return 0;
}

static int brcmf_sdio_wait_fw_ready(struct sdpcm_shared *sh)
{
    struct brcmf_core *core = bus->sdio_core;
    uint32_t top_shaddr = bus->ci->rambase + bus->ci->ramsize - 4;
    uint32_t sr_shaddr = (!bus->ci->rambase && bus->ci->srsize > 0 &&
                          bus->ci->ramsize > bus->ci->srsize)
                         ? (top_shaddr - bus->ci->srsize) : top_shaddr;
    uint32_t shaddr = top_shaddr;
    uint32_t addr_le = 0;
    uint32_t addr = 0;
    uint32_t alt_addr = 0;
    uint32_t hmb_data = 0;
    bool sr_cap = false;
    int attempt;
    int err = 0;

    brcm_detected_shaddr = 0;
    memset(sh, 0, sizeof(*sh));

    for (attempt = 0; attempt < 40; attempt++) {
        hmb_data = brcmf_sdiod_readl(core->base + SD_REG(tohostmailboxdata), &err);
        if (!err && (hmb_data & (HMB_DATA_DEVREADY | HMB_DATA_FWREADY))) {
            brcmf_sdiod_writel(core->base + SD_REG(tosbmailbox), SMB_INT_ACK, &err);
        }

        sr_cap = (!bus->ci->rambase) && brcmf_chip_sr_capable();
        shaddr = sr_cap ? sr_shaddr : top_shaddr;

        err = brcmf_sdiod_ramrw(false, shaddr, (uint8_t *)&addr_le, 4);
        if (!err) {
            addr = le32_to_cpu(addr_le);
            if (brcmf_sdio_valid_shared_address(addr)) {
                err = brcmf_sdio_readshared_at(shaddr, sh);
                if (!err) {
                    brcm_detected_shaddr = shaddr;
                    brcm_log("wlan: fw ready ram=0x%x sr=0x%x sr_cap=%d shaddr=0x%x shared=0x%x hmb=0x%08x\\n",
                             bus->ci->ramsize, bus->ci->srsize, sr_cap ? 1 : 0,
                             shaddr, addr, hmb_data);
                    return 0;
                }
            }
        }

        /* If firmware already signaled FWREADY/DEVREADY and we have a distinct
         * SR/non-SR candidate address, probe the alternate address too. */
        if (sr_shaddr != top_shaddr &&
            (hmb_data & (HMB_DATA_DEVREADY | HMB_DATA_FWREADY))) {
            uint32_t alt_shaddr = (shaddr == sr_shaddr) ? top_shaddr : sr_shaddr;
            uint32_t alt_le = 0;
            if (brcmf_sdiod_ramrw(false, alt_shaddr, (uint8_t *)&alt_le, 4) == 0) {
                alt_addr = le32_to_cpu(alt_le);
                if (brcmf_sdio_valid_shared_address(alt_addr)) {
                    if (brcmf_sdio_readshared_at(alt_shaddr, sh) == 0) {
                        brcm_detected_shaddr = alt_shaddr;
                        brcm_log("wlan: fw ready (alt) ram=0x%x sr=0x%x sr_cap=%d shaddr=0x%x shared=0x%x hmb=0x%08x\\n",
                                 bus->ci->ramsize, bus->ci->srsize, sr_cap ? 1 : 0,
                                 alt_shaddr, alt_addr, hmb_data);
                        return 0;
                    }
                }
            }
        }

        usleep(50000);
    }

    brcm_log("firmware ready timeout: hmb=0x%08x shared=0x%08x alt=0x%08x ram=0x%x sr=0x%x sr_cap=%d err=%d\\n",
          hmb_data, addr, alt_addr, bus->ci->ramsize, bus->ci->srsize, sr_cap ? 1 : 0, err);
    return err ? err : -ETIMEDOUT;
}''',
    ),
])

# 2. Patch brcm/firmware.c (%pM -> explicit hex MAC)
patch_file("brcm/firmware.c", [
    (
        "macaddr_fmt",
        '''static void brcmf_fw_add_macaddr(struct nvram_parser *nvp, uint8_t *mac)
{
    int len;

    len = snprintf((char*)&nvp->nvram[nvp->nvram_len], BRCMF_FW_MACADDR_LEN + 1,
            BRCMF_FW_MACADDR_FMT, mac);
    WARN_ON(len != BRCMF_FW_MACADDR_LEN);
    nvp->nvram_len += len + 1;
}

static void brcmf_fw_add_il0macaddr(struct nvram_parser *nvp, uint8_t *mac)
{
    int len;

    len = snprintf((char *)&nvp->nvram[nvp->nvram_len], BRCMF_FW_IL0MACADDR_LEN + 1,
            BRCMF_FW_IL0MACADDR_FMT, mac);
    WARN_ON(len != BRCMF_FW_IL0MACADDR_LEN);
    nvp->nvram_len += len + 1;
}''',
        '''static void brcmf_fw_add_macaddr(struct nvram_parser *nvp, uint8_t *mac)
{
    int len;

    len = snprintf((char*)&nvp->nvram[nvp->nvram_len], BRCMF_FW_MACADDR_LEN + 1,
            "macaddr=%02x:%02x:%02x:%02x:%02x:%02x",
            mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
    WARN_ON(len != BRCMF_FW_MACADDR_LEN);
    nvp->nvram_len += len + 1;
}

static void brcmf_fw_add_il0macaddr(struct nvram_parser *nvp, uint8_t *mac)
{
    int len;

    len = snprintf((char *)&nvp->nvram[nvp->nvram_len], BRCMF_FW_IL0MACADDR_LEN + 1,
            "il0macaddr=%02x:%02x:%02x:%02x:%02x:%02x",
            mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
    WARN_ON(len != BRCMF_FW_IL0MACADDR_LEN);
    nvp->nvram_len += len + 1;
}''',
    ),
])

# 3. Patch brcm/command.c (non-fatal country set + readable MAC logs)
patch_file("brcm/command.c", [
    (
        "mac_logs",
        '''        } else {
            memcpy(mac_addr, desired_mac, sizeof(mac_addr));
            brcm_log("Applied cur_etheraddr override %pM\\n", desired_mac);
        }
    }

    /* retreive mac address */
    err = brcmf_fil_iovar_data_get(0, "cur_etheraddr", mac_addr,
                       sizeof(mac_addr));
    if (err < 0) {
        brcm_log("Retrieving cur_etheraddr failed, %d\\n", err);
        goto done;
    }
    if (brcmf_fw_get_macaddr(desired_mac) &&
        memcmp(mac_addr, desired_mac, sizeof(mac_addr)) != 0) {
        brcm_log("cur_etheraddr mismatch: want %pM got %pM\\n",
                desired_mac, mac_addr);
    } else {
        brcm_log("cur_etheraddr active %pM\\n", mac_addr);
    }''',
        '''        } else {
            memcpy(mac_addr, desired_mac, sizeof(mac_addr));
            brcm_log("Applied cur_etheraddr override %02x:%02x:%02x:%02x:%02x:%02x\\n",
                     desired_mac[0], desired_mac[1], desired_mac[2],
                     desired_mac[3], desired_mac[4], desired_mac[5]);
        }
    }

    /* retreive mac address */
    err = brcmf_fil_iovar_data_get(0, "cur_etheraddr", mac_addr,
                       sizeof(mac_addr));
    if (err < 0) {
        brcm_log("Retrieving cur_etheraddr failed, %d\\n", err);
        goto done;
    }
    if (brcmf_fw_get_macaddr(desired_mac) &&
        memcmp(mac_addr, desired_mac, sizeof(mac_addr)) != 0) {
        brcm_log("cur_etheraddr mismatch: want %02x:%02x:%02x:%02x:%02x:%02x got %02x:%02x:%02x:%02x:%02x:%02x\\n",
                desired_mac[0], desired_mac[1], desired_mac[2],
                desired_mac[3], desired_mac[4], desired_mac[5],
                mac_addr[0], mac_addr[1], mac_addr[2],
                mac_addr[3], mac_addr[4], mac_addr[5]);
    } else {
        brcm_log("cur_etheraddr active %02x:%02x:%02x:%02x:%02x:%02x\\n",
                 mac_addr[0], mac_addr[1], mac_addr[2],
                 mac_addr[3], mac_addr[4], mac_addr[5]);
    }''',
    ),
    (
        "country_nonfatal",
        '''    err = brcmf_fil_iovar_data_set(0, "country", &ccreq, sizeof(ccreq));
    if (err) {
        brcm_log("Firmware rejected country setting\\n");
        return err;
    }''',
        '''    err = brcmf_fil_iovar_data_set(0, "country", &ccreq, sizeof(ccreq));
    if (err) {
        brcm_log("Firmware rejected country setting (%d), keeping default\\n", err);
        err = 0;
    }''',
    ),
    (
        "dynamic_wpaie",
        '''    /* A normal (non P2P) connection request setup. */
    const char ie[22] = {0x30, 0x14, 0x01, 0x00, 0x00, 0x0f, 0xac, 0x04, 
                         0x01, 0x00, 0x00, 0x0f, 0xac, 0x04, 0x01, 0x00, 
                         0x00, 0x0f, 0xac, 0x02, 0x80, 0x00};

    brcmf_fil_iovar_data_set(0, "wpaie", ie, sizeof(ie));''',
        '''    /* Match the target AP's RSN group/pairwise cipher (e.g. TKIP=0x02 group
     * cipher on WPA/WPA2 mixed-psk APs, CCMP=0x04 on WPA2-only APs). */
    extern void brcm_lookup_rsn_ciphers(const char *ssid, uint8_t *group_cipher, uint8_t *pairwise_cipher);
    uint8_t rsn_grp = 0x04, rsn_pws = 0x04;
    brcm_lookup_rsn_ciphers(ssid, &rsn_grp, &rsn_pws);
    brcm_log("wlan: connect ssid='%s' rsn_grp=0x%02x rsn_pws=0x%02x\\n", ssid, rsn_grp, rsn_pws);
    uint8_t ie[22] = {0x30, 0x14, 0x01, 0x00, 0x00, 0x0f, 0xac, rsn_grp,
                      0x01, 0x00, 0x00, 0x0f, 0xac, rsn_pws, 0x01, 0x00,
                      0x00, 0x0f, 0xac, 0x02, 0x80, 0x00};

    brcmf_fil_iovar_data_set(0, "wpaie", ie, sizeof(ie));''',
    ),
])

print("[build-raspix-wland] patched brcm.c, firmware.c, command.c successfully")
PY

CFLAGS=(
    -march=armv8-a
    -Wno-incompatible-pointer-types
    -Wno-int-conversion
    -Wno-implicit-function-declaration
    -Wall -Wextra -fPIC
    -fno-builtin-memcpy -fno-builtin-memmove -fno-builtin-memset
    -Wno-unused-parameter
    -mno-outline-atomics
    -std=c99
    -D__ewokos__=1
    -DARCH_BOOST
    -O2
    "-I${UPSTREAM_WLAN}"
    "-I${UPSTREAM_WLAN}/brcm"
    "-I${EWOKOS_SDK}/include"
)

for src in brcm/brcm.c brcm/firmware.c brcm/command.c; do
    obj="${WORK_DIR}/${src%.c}.o"
    echo "[build-raspix-wland] CC ${src}"
    "${CC}" "${CFLAGS[@]}" -c "${WORK_DIR}/${src}" -o "${obj}"
done

OBJS=(
    "${UPSTREAM_OBJ}/sdio/sdhci.o"
    "${UPSTREAM_OBJ}/sdio/mmc.o"
    "${UPSTREAM_OBJ}/sdio/sdio.o"
    "${UPSTREAM_OBJ}/utils/qbuf.o"
    "${UPSTREAM_OBJ}/utils/utils.o"
    "${UPSTREAM_OBJ}/utils/log.o"
    "${UPSTREAM_OBJ}/utils/skb.o"
    "${UPSTREAM_OBJ}/utils/config.o"
    "${UPSTREAM_OBJ}/utils/pbkdf2.o"
    "${WORK_DIR}/brcm/brcm.o"
    "${UPSTREAM_OBJ}/brcm/chip.o"
    "${WORK_DIR}/brcm/firmware.o"
    "${UPSTREAM_OBJ}/brcm/firmware_43430.o"
    "${UPSTREAM_OBJ}/brcm/firmware_43436.o"
    "${WORK_DIR}/brcm/command.o"
    "${UPSTREAM_OBJ}/brcm/console.o"
    "${UPSTREAM_OBJ}/main.o"
)

echo "[build-raspix-wland] LD ${OUT_BIN}"
"${LD}" -Ttext=100 "${OBJS[@]}" -o "${OUT_BIN}" \
    "-L${EWOKOS_SDK}/lib" \
    -ltinyjson -larch_bcm283x \
    --start-group -lewoksys -lc -lgloss -lopenlibm --end-group

ls -lh "${OUT_BIN}"
