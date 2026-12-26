# EwokOS Desktop — Multi-Board Architecture (`boards/`)

Each hardware platform supported by `desktop` (`ewokos/projects/nshdesk`) is declared as a self-contained directory under `boards/<board>/`.

## Selecting a Board

```sh
# List all available boards
make boards

# Default board (QEMU virt aarch64 — backward-compatible)
make deploy-image
make run

# Raspberry Pi Zero 2 W (BCM2710A1, raspix AArch64)
make BOARD=raspi-zero2w ewokos-base      # build upstream raspix kernel + SDK + base rootfs (once)
make BOARD=raspi-zero2w sdcard-image     # build bootable MBR SD-card image (.img)
make BOARD=raspi-zero2w flash SD_DISK=/dev/diskN
```

Build outputs are isolated per board so switching between `BOARD=virt` and hardware boards never clobbers compiled objects, SDK links, or disk images:

- `BOARD=virt` (default): `build/ewokos/aarch64/` and `build/deploy/root_aarch64-desk.img`
- Any other `<board>`: `build/ewokos/<board>/` and `build/deploy/<board>/`

## Board Contract (`boards/<board>/board.mk`)

To add a new hardware platform (e.g. `raspi4`, `raspi5`, `orangepi`, `qcom-8gen3`, `spacemit-k3`), create `boards/<name>/board.mk` plus its `init0.rd`, `display.json`, and optional `overlay/` / boot config files — no edits to the root `Makefile` or scripts are required.

| Variable | Required | Description |
|---|---|---|
| `BOARD_NAME` | yes | Human-readable display name |
| `BOARD_ARCH` | yes | Target architecture (`aarch64`, etc.) |
| `BOARD_EWOKOS_HW` | yes | Upstream EwokOS `HW` name (`virt`, `raspix`, `raspi5`, ...) |
| `BOARD_EWOKOS_DIR` | yes | Upstream board root (`$(EWOKOS_DIR)/porting.qemu`, `$(EWOKOS_DIR)/hardwares/raspix`, ...) |
| `BOARD_EWOKOS_SDK` | yes | Upstream SDK path (`$(EWOKOS_DIR)/system/build_$(BOARD_ARCH)/$(BOARD_EWOKOS_HW)`) |
| `BOARD_BASE_ROOTFS_DIR` | opt | Upstream built rootfs directory (preferred when present; fast copy) |
| `BOARD_BASE_ROOTFS_IMG` | opt | Upstream ext3 rootfs image fallback (unpacked via `debugfs`) |
| `BOARD_BSP_LIBS` | yes | Linker flags for board BSP libs (e.g. `-lbsp -lvideocore -larch_bcm283x`) |
| `BOARD_TCC_BSP_LIBS` | yes | C string-literal list for on-device `/bin/tcc` auto-linking (e.g. `"bsp","videocore","arch_bcm283x"`) |
| `BOARD_EXTRA_BINS` | opt | Extra binaries from `native/` to build & install (e.g. `fbdisplayd` on `virt`) |
| `BOARD_INIT_RD` | yes | Path to board's `/etc/init0.rd` boot script |
| `BOARD_DISPLAY_JSON` | yes | Path to board's `/etc/display.json` display config |
| `BOARD_OVERLAY_DIR` | opt | Extra static files merged into rootfs (e.g. `/etc/kernel/kernel.conf`) |
| `BOARD_ROOTFS_SIZE` | yes | ext3 rootfs image size (`1024M`, `768M`, ...) |
| `BOARD_IMAGE_FORMAT` | yes | `rootfs-ext3` (QEMU) or `sdcard-mbr` (bootable FAT32 + ext3 SD card) |
| `BOARD_KERNEL_IMG` | if `sdcard-mbr` | Upstream kernel image (e.g. `$(BOARD_EWOKOS_DIR)/kernel/kernel8.img`) |
| `BOARD_KERNEL_DST` | if `sdcard-mbr` | Destination filename inside FAT32 `bootfs` (e.g. `kernel8.img`) |
| `BOARD_BOOTFS_DIR` | if `sdcard-mbr` | Upstream firmware/DTB directory (`$(EWOKOS_DIR)/tools/bootfs/raspix`) |
| `BOARD_BOOTFS_EXTRA` | opt | Board-specific bootfs overrides copied last (e.g. `boards/<board>/config.txt`) |
| `BOARD_BOOTFS_SIZE_MB` | if `sdcard-mbr` | FAT32 partition 1 size in MiB (default `128`) |
| `BOARD_BOOTFS_LABEL` | opt | FAT32 volume label (default `bootfs`) |
