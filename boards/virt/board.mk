# Board descriptor: QEMU virt (AArch64) — default development target.
BOARD_NAME            = QEMU virt (AArch64)
BOARD_ARCH            = aarch64
BOARD_EWOKOS_HW       = virt
BOARD_EWOKOS_DIR      = $(EWOKOS_DIR)/porting.qemu
BOARD_EWOKOS_SDK      = $(EWOKOS_DIR)/system/build_$(BOARD_ARCH)/$(BOARD_EWOKOS_HW)
BOARD_BASE_ROOTFS_DIR =
BOARD_BASE_ROOTFS_IMG = $(BOARD_EWOKOS_DIR)/system/root_$(BOARD_ARCH).img

BOARD_BSP_LIBS        = -lbsp -larch_virt
BOARD_TCC_BSP_LIBS    = "bsp","arch_virt"
BOARD_EXTRA_BINS      = fbdisplayd

BOARD_INIT_RD         = etc/init0.rd
BOARD_DISPLAY_JSON    = etc/display.json
BOARD_OVERLAY_DIR     =
BOARD_ROOTFS_SIZE     = 1024M
BOARD_IMAGE_FORMAT    = rootfs-ext3
