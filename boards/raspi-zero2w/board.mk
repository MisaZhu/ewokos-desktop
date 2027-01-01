# Board descriptor: Raspberry Pi Zero 2 W (BCM2710A1, 4x Cortex-A53, 512MB RAM).
# Uses upstream EwokOS `hardwares/raspix` (AArch64, 4KB pages, Mailbox HDMI fb,
# DWC2 USB HID, CYW43436 SDIO Wi-Fi, VC4 HDMI audio).
BOARD_NAME            = Raspberry Pi Zero 2 W (BCM2710A1, raspix AArch64)
BOARD_ARCH            = aarch64
BOARD_EWOKOS_HW       = raspix
BOARD_EWOKOS_DIR      = $(EWOKOS_DIR)/hardwares/raspix
BOARD_EWOKOS_SDK      = $(EWOKOS_DIR)/system/build_$(BOARD_ARCH)/$(BOARD_EWOKOS_HW)
BOARD_BASE_ROOTFS_DIR = $(BOARD_EWOKOS_DIR)/system/build_$(BOARD_ARCH)
BOARD_BASE_ROOTFS_IMG = $(BOARD_EWOKOS_DIR)/system/root_$(BOARD_ARCH).img

# Link order matters: libbsp -> libvideocore -> libarch_bcm283x (upstream raspix make.inc)
BOARD_BSP_LIBS        = -lbsp -lvideocore -larch_bcm283x
BOARD_TCC_BSP_LIBS    = "bsp","videocore","arch_bcm283x"
# Cortex-A53 in-order dual-issue tuning & pure-SW 3D tuning (isolated to raspi-zero2w;
# virt/Unkernel keeps default 512px shadow map, V4_OPAQUE WASM-JIT guard, and edge AA).
BOARD_CFLAGS          = -mcpu=cortex-a53 -mtune=cortex-a53 \
                        -DSDESK_NATIVE_CPU=1 \
                        -DSDESK_SHADOW_SIZE=256 \
                        -DSDESK_SW_DEFAULT_THREADS=3 \
                        -DSDESK_SW_NO_DEFAULT_AA=1
# Build board-local patched /drivers/raspix/fbdisplayd (fixes SHM reallocation
# on live resolution switch + guards Zero 2 W 1280x720 / 48MB GPU limits),
# /drivers/raspix/wland (fixes BCM43436 sr_control1 & NVRAM MAC format),
# /drivers/raspix/btd (Synaptics SYN43430B0/A1 firmware + SoC GPIO 42 BT_ON for Zero 2 W),
# and /bin/cpuboost (raises ARM clock from 600 MHz idle to 1000 MHz via VideoCore mailbox),
# and /drivers/raspix/hdmi_soundd (reads real 163.68 MHz CM_HSM & exact pixel clock
# plus spec-compliant 192-frame IEC60958 B-frame preamble & channel status).
BOARD_EXTRA_BINS      = fbdisplayd hdmi_soundd wland btd cpuboost

BOARD_INIT_RD         = boards/raspi-zero2w/init0.rd
BOARD_DISPLAY_JSON    = boards/raspi-zero2w/display.json
BOARD_OVERLAY_DIR     = boards/raspi-zero2w/overlay
BOARD_ROOTFS_SIZE     = 768M
BOARD_IMAGE_FORMAT    = sdcard-mbr

# Bootable MBR SD-card image settings (Partition 1: FAT32 bootfs, Partition 2: ext3 rootfs)
BOARD_KERNEL_IMG      = $(BOARD_EWOKOS_DIR)/kernel/kernel8.img
BOARD_KERNEL_DST      = kernel8.img
BOARD_BOOTFS_DIR      = $(EWOKOS_DIR)/tools/bootfs/raspix
BOARD_BOOTFS_EXTRA    = boards/raspi-zero2w/config.txt
BOARD_BOOTFS_SIZE_MB  = 128
BOARD_BOOTFS_LABEL    = bootfs
