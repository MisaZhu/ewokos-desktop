# Board descriptor: Linux Unkernel (AArch64 browser VM — /dev/fb0 + evdev + AF_UNIX).
# Builds 100% static musl ARM64 ELF binaries (deskd, deskhold, ewok, nsh) and
# stages a complete desktop rootfs overlay + tarball ready for Unkernel or any
# Linux ARM64 kernel with fbdev/evdev.
BOARD_NAME            = Linux Unkernel (AArch64 fbdev+evdev)
BOARD_OS              = linux
BOARD_ARCH            = aarch64
BOARD_IMAGE_FORMAT    = rootfs-overlay
BOARD_OVERLAY_DIR     = boards/linux-unkernel/overlay
LINUX_ZIG_TARGET      = aarch64-linux-musl
