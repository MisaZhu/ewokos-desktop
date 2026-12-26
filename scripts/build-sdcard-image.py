#!/usr/bin/env python3
"""Build a bootable MBR SD-card disk image (Partition 1: FAT32 bootfs, Partition 2: ext3 rootfs).

Runs completely in userspace with zero sudo / mount / DiskArbitration / mtools
dependencies on both macOS and Linux. Validates the generated FAT32 bootfs with
`fsck_msdos` (macOS) or `fsck.vfat` (Linux) when available.

Layout (matches upstream EwokOS tools/makesd.sh):
  Sector 0                : MBR partition table (0x55AA)
  Partition 1 (0x0C, LBA) : FAT32 bootfs, start LBA 2048 (1 MiB aligned), size bootfs-mb MiB
  Partition 2 (0x83)      : ext3 rootfs, start LBA 2048 + p1_sectors, exact size of rootfs.img
"""

import argparse
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Dict, List, Optional, Tuple

SECTOR_SIZE = 512
PART1_START_LBA = 2048  # 1 MiB aligned (matches upstream tools/makesd.sh)
FAT32_EOC = 0x0FFFFFFF
FAT32_FREE = 0x00000000
VALID_SHORT_CHARS = set("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!#$%&'()-@^_`{}~")


def dos_datetime(ts: Optional[float] = None) -> Tuple[int, int]:
    t = time.localtime(ts if ts is not None else time.time())
    year = max(1980, min(2107, t.tm_year))
    dos_time = ((t.tm_hour & 0x1F) << 11) | ((t.tm_min & 0x3F) << 5) | ((t.tm_sec // 2) & 0x1F)
    dos_date = (((year - 1980) & 0x7F) << 9) | ((t.tm_mon & 0x0F) << 5) | (t.tm_mday & 0x1F)
    return dos_time, dos_date


def lfn_checksum(short_name_11: bytes) -> int:
    s = 0
    for b in short_name_11:
        s = (((s & 1) << 7) + (s >> 1) + b) & 0xFF
    return s


def is_pure_83(name: str) -> bool:
    if not name or name in (".", "..") or name.startswith(".") or name.endswith("."):
        return False
    if name.count(".") > 1:
        return False
    parts = name.split(".")
    base = parts[0]
    ext = parts[1] if len(parts) == 2 else ""
    if not (1 <= len(base) <= 8) or len(ext) > 3:
        return False
    return all(c in VALID_SHORT_CHARS for c in base + ext)


def make_short_name(name: str, used: set) -> Tuple[bytes, bool, int]:
    """Return (11-byte 8.3 name, needs_lfn, nt_res).

    Pure 8.3 names (including all-lowercase base/ext like `config.txt`, `kernel8.img`,
    `start.elf`) use standard FAT NTRes case bits (0x08/0x10) with NO redundant LFN
    entries — matching macOS `newfs_msdos` and Linux `mkfs.vfat` so legacy bootloaders
    like Raspberry Pi `bootcode.bin` / `start.elf` see clean 8.3 entries.
    """
    if is_pure_83(name):
        parts = name.split(".")
        base = parts[0].ljust(8)[:8]
        ext = (parts[1] if len(parts) == 2 else "").ljust(3)[:3]
        raw = (base + ext).encode("ascii")
        if raw not in used:
            used.add(raw)
            return raw, False, 0x00

    # Sanitize for 8.3 lossy conversion + numeric tail (~1, ~2, ...)
    stripped = name.lstrip(" .")
    dot_idx = stripped.rfind(".")
    if dot_idx > 0:
        raw_base = stripped[:dot_idx]
        raw_ext = stripped[dot_idx + 1 :]
    else:
        raw_base = stripped
        raw_ext = ""

    clean_base = "".join(c if c in VALID_SHORT_CHARS else "_" for c in raw_base.upper().replace(" ", "").replace(".", ""))
    clean_ext = "".join(c if c in VALID_SHORT_CHARS else "_" for c in raw_ext.upper().replace(" ", ""))[:3]
    if not clean_base:
        clean_base = "FILE"

    # Fits 8.3 cleanly when uppercased: use NTRes case flags if base/ext are each
    # uniformly upper or lower case (no LFN needed), otherwise emit LFN.
    if (
        1 <= len(clean_base) <= 8
        and len(clean_ext) <= 3
        and clean_base == raw_base.upper()
        and clean_ext == raw_ext.upper()
        and name.count(".") <= 1
        and not name.startswith(".")
    ):
        cand = (clean_base.ljust(8) + clean_ext.ljust(3)).encode("ascii")
        if cand not in used:
            used.add(cand)
            base_uniform = (raw_base == raw_base.lower()) or (raw_base == raw_base.upper())
            ext_uniform = (raw_ext == raw_ext.lower()) or (raw_ext == raw_ext.upper())
            if base_uniform and ext_uniform:
                nt_res = 0
                if raw_base != raw_base.upper():
                    nt_res |= 0x08  # lowercase base
                if raw_ext and raw_ext != raw_ext.upper():
                    nt_res |= 0x10  # lowercase ext
                return cand, False, nt_res
            return cand, True, 0x00

    for n in range(1, 999999):
        tail = f"~{n}"
        prefix = clean_base[: 8 - len(tail)]
        cand = ((prefix + tail).ljust(8) + clean_ext.ljust(3)).encode("ascii")
        if cand not in used:
            used.add(cand)
            return cand, True, 0x00
    raise RuntimeError(f"Could not allocate unique 8.3 name for {name!r}")


def build_lfn_entries(name: str, short_name_11: bytes) -> bytes:
    chk = lfn_checksum(short_name_11)
    u16 = [ord(c) for c in name]
    if len(u16) % 13 != 0:
        u16.append(0x0000)
        while len(u16) % 13 != 0:
            u16.append(0xFFFF)
    chunks = [u16[i : i + 13] for i in range(0, len(u16), 13)]
    out = bytearray()
    total = len(chunks)
    for idx in range(total - 1, -1, -1):
        seq = (idx + 1) | (0x40 if idx == total - 1 else 0x00)
        ch = chunks[idx]
        part1 = struct.pack("<5H", *ch[0:5])
        part2 = struct.pack("<6H", *ch[5:11])
        part3 = struct.pack("<2H", *ch[11:13])
        out += struct.pack("<B10sBBB12sH4s", seq, part1, 0x0F, 0x00, chk, part2, 0x0000, part3)
    return bytes(out)


def build_short_entry(
    short_name_11: bytes,
    attr: int,
    first_cluster: int,
    file_size: int,
    dos_time: int,
    dos_date: int,
    nt_res: int = 0,
) -> bytes:
    hi = (first_cluster >> 16) & 0xFFFF
    lo = first_cluster & 0xFFFF
    return struct.pack(
        "<11sBBBHHHHHHHL",
        short_name_11,
        attr,
        nt_res,  # NTRes (0x08=lowercase base, 0x10=lowercase ext)
        0,  # CrtTimeTenth
        dos_time,
        dos_date,
        dos_date,
        hi,
        dos_time,
        dos_date,
        lo,
        file_size,
    )


class Fat32Builder:
    def __init__(self, total_sectors: int, hidden_sectors: int, volume_label: str):
        self.total_sectors = total_sectors
        self.hidden_sectors = hidden_sectors
        self.volume_label = (volume_label or "bootfs")[:11]
        self.reserved_sectors = 32
        self.num_fats = 2

        # Pick sectors_per_cluster so cluster count is guaranteed >= 65525 (strict FAT32)
        spc = 1
        for candidate in (8, 4, 2, 1):
            approx_clusters = (total_sectors - self.reserved_sectors) // candidate
            if approx_clusters >= 66000:
                spc = candidate
                break
        self.spc = spc
        self.cluster_bytes = self.spc * SECTOR_SIZE

        # Solve exact fat_size (in sectors)
        fat_size = 1
        for _ in range(16):
            data_sectors = total_sectors - self.reserved_sectors - self.num_fats * fat_size
            num_clusters = data_sectors // self.spc
            needed_fat = ((num_clusters + 2) * 4 + SECTOR_SIZE - 1) // SECTOR_SIZE
            if needed_fat == fat_size:
                break
            fat_size = needed_fat

        self.fat_size = fat_size
        self.data_start_sector = self.reserved_sectors + self.num_fats * self.fat_size
        self.num_clusters = (total_sectors - self.data_start_sector) // self.spc
        if self.num_clusters < 65525:
            raise ValueError(
                f"FAT32 partition too small ({total_sectors} sectors -> {self.num_clusters} clusters < 65525)"
            )

        self.fat: List[int] = [FAT32_FREE] * (self.num_clusters + 2)
        self.fat[0] = 0x0FFFFFF8
        self.fat[1] = FAT32_EOC
        self.next_cluster = 2
        self.cluster_data: Dict[int, bytes] = {}

    def alloc_clusters(self, count: int) -> List[int]:
        if count <= 0:
            return []
        if self.next_cluster + count > self.num_clusters + 2:
            raise RuntimeError("FAT32 bootfs partition ran out of space")
        clusters = list(range(self.next_cluster, self.next_cluster + count))
        self.next_cluster += count
        for i, c in enumerate(clusters):
            self.fat[c] = clusters[i + 1] if i + 1 < len(clusters) else FAT32_EOC
        return clusters

    def store_bytes(self, data: bytes) -> int:
        if not data:
            return 0
        n_clus = (len(data) + self.cluster_bytes - 1) // self.cluster_bytes
        clusters = self.alloc_clusters(n_clus)
        for i, c in enumerate(clusters):
            chunk = data[i * self.cluster_bytes : (i + 1) * self.cluster_bytes]
            if len(chunk) < self.cluster_bytes:
                chunk = chunk + b"\x00" * (self.cluster_bytes - len(chunk))
            self.cluster_data[c] = chunk
        return clusters[0]

    def write_directory(self, src_dir: Path, parent_cluster: int, is_root: bool) -> int:
        # Pre-compute directory entry metadata so all clusters of this directory are
        # allocated contiguously starting at dir_first_cluster (cluster 2 for root).
        used_83: set = set()
        now_t, now_d = dos_datetime()
        items = [p for p in sorted(src_dir.iterdir(), key=lambda p: p.name.lower()) if p.name not in (".DS_Store",)]

        planned = []
        entry_slots = 1 if is_root else 2  # volume label (root) or "." + ".." (subdir)
        for item in items:
            short_11, needs_lfn, nt_res = make_short_name(item.name, used_83)
            lfn_bytes = build_lfn_entries(item.name, short_11) if needs_lfn else b""
            entry_slots += (len(lfn_bytes) // 32) + 1
            planned.append((item, short_11, lfn_bytes, nt_res))

        dir_bytes_len = max(self.cluster_bytes, ((entry_slots * 32 + self.cluster_bytes - 1) // self.cluster_bytes) * self.cluster_bytes)
        n_clus = dir_bytes_len // self.cluster_bytes
        clusters = self.alloc_clusters(n_clus)
        dir_first_cluster = clusters[0]
        if is_root:
            assert dir_first_cluster == 2, "Root directory must start at cluster 2"

        dir_entries = bytearray()
        if is_root:
            vol_lab = self.volume_label.upper().ljust(11)[:11].encode("ascii")
            dir_entries += build_short_entry(vol_lab, 0x08, 0, 0, now_t, now_d)
        else:
            dir_entries += build_short_entry(b".          ", 0x10, dir_first_cluster, 0, now_t, now_d)
            dir_entries += build_short_entry(b"..         ", 0x10, 0 if parent_cluster == 2 else parent_cluster, 0, now_t, now_d)

        for item, short_11, lfn_bytes, nt_res in planned:
            st = item.stat()
            ft, fd = dos_datetime(st.st_mtime)
            if item.is_dir():
                sub_clus = self.write_directory(item, dir_first_cluster, is_root=False)
                if lfn_bytes:
                    dir_entries += lfn_bytes
                dir_entries += build_short_entry(short_11, 0x10, sub_clus, 0, ft, fd, nt_res)
            elif item.is_file():
                payload = item.read_bytes()
                first_clus = self.store_bytes(payload)
                if lfn_bytes:
                    dir_entries += lfn_bytes
                dir_entries += build_short_entry(short_11, 0x20, first_clus, len(payload), ft, fd, nt_res)

        dir_entries += b"\x00" * (dir_bytes_len - len(dir_entries))
        for i, c in enumerate(clusters):
            self.cluster_data[c] = bytes(dir_entries[i * self.cluster_bytes : (i + 1) * self.cluster_bytes])
        return dir_first_cluster

    def build_bpb(self) -> bytes:
        bpb = bytearray(SECTOR_SIZE)
        vol_lab = self.volume_label.upper().ljust(11)[:11].encode("ascii")
        struct.pack_into(
            "<3s8sHBHBHHBHHHLL",
            bpb,
            0,
            b"\xEB\x58\x90",  # BS_jmpBoot
            b"MSDOS5.0",      # BS_OEMName
            SECTOR_SIZE,      # BPB_BytsPerSec
            self.spc,         # BPB_SecPerClus
            self.reserved_sectors,
            self.num_fats,
            0,                # BPB_RootEntCnt
            0,                # BPB_TotSec16
            0xF8,             # BPB_Media
            0,                # BPB_FATSz16
            63,               # BPB_SecPerTrk
            255,              # BPB_NumHeads
            self.hidden_sectors,
            self.total_sectors,
        )
        struct.pack_into(
            "<LHHLHH12sBBBL11s8s",
            bpb,
            36,
            self.fat_size,    # BPB_FATSz32
            0,                # BPB_ExtFlags
            0,                # BPB_FSVer
            2,                # BPB_RootClus
            1,                # BPB_FSInfo
            6,                # BPB_BkBootSec
            b"\x00" * 12,
            0x80,             # BS_DrvNum
            0,                # BS_Reserved1
            0x29,             # BS_BootSig
            0x20261226,       # BS_VolID
            vol_lab,          # BS_VolLab
            b"FAT32   ",      # BS_FilSysType
        )
        bpb[510] = 0x55
        bpb[511] = 0xAA
        return bytes(bpb)

    def build_fsinfo(self) -> bytes:
        fsi = bytearray(SECTOR_SIZE)
        used = self.next_cluster - 2
        free_count = max(0, self.num_clusters - used)
        nxt_free = self.next_cluster if self.next_cluster < self.num_clusters + 2 else 0xFFFFFFFF
        struct.pack_into("<L", fsi, 0, 0x41615252)
        struct.pack_into("<LLL", fsi, 484, 0x61417272, free_count, nxt_free)
        struct.pack_into("<L", fsi, 508, 0xAA550000)
        return bytes(fsi)

    def write_to_file(self, out_path: Path) -> None:
        fat_bytes = bytearray(self.fat_size * SECTOR_SIZE)
        for i, val in enumerate(self.fat):
            struct.pack_into("<L", fat_bytes, i * 4, val & 0x0FFFFFFF)

        bpb = self.build_bpb()
        fsi = self.build_fsinfo()

        with out_path.open("wb") as f:
            f.truncate(self.total_sectors * SECTOR_SIZE)
            # Primary + Backup boot sector & FSInfo
            f.seek(0)
            f.write(bpb)
            f.seek(1 * SECTOR_SIZE)
            f.write(fsi)
            f.seek(6 * SECTOR_SIZE)
            f.write(bpb)
            f.seek(7 * SECTOR_SIZE)
            f.write(fsi)

            # FAT1 & FAT2
            for fi in range(self.num_fats):
                f.seek((self.reserved_sectors + fi * self.fat_size) * SECTOR_SIZE)
                f.write(fat_bytes)

            # Allocated data clusters
            for clus, data in sorted(self.cluster_data.items()):
                sec = self.data_start_sector + (clus - 2) * self.spc
                f.seek(sec * SECTOR_SIZE)
                f.write(data)


def encode_chs(lba: int) -> bytes:
    """Encode LBA into clamped MBR CHS triple (standard 255 heads, 63 sectors/track)."""
    hpc = 255
    spt = 63
    c = lba // (hpc * spt)
    temp = lba % (hpc * spt)
    h = temp // spt
    s = (temp % spt) + 1
    if c > 1023:
        c, h, s = 1023, 254, 63
    return bytes([h & 0xFF, ((c >> 2) & 0xC0) | (s & 0x3F), c & 0xFF])


def build_mbr(p1_start: int, p1_sectors: int, p2_start: int, p2_sectors: int) -> bytes:
    mbr = bytearray(SECTOR_SIZE)
    # Disk signature
    struct.pack_into("<L", mbr, 440, 0x45574F4B)  # "EWOK"

    def write_part(slot: int, ptype: int, start_lba: int, num_sectors: int, bootable: bool = False) -> None:
        off = 446 + slot * 16
        status = 0x80 if bootable else 0x00
        start_chs = encode_chs(start_lba)
        end_chs = encode_chs(start_lba + num_sectors - 1)
        struct.pack_into(
            "<B3sB3sLL",
            mbr,
            off,
            status,
            start_chs,
            ptype,
            end_chs,
            start_lba,
            num_sectors,
        )

    write_part(0, 0x0C, p1_start, p1_sectors, bootable=True)   # FAT32 LBA (bootfs)
    write_part(1, 0x83, p2_start, p2_sectors, bootable=False)  # Linux ext3 (rootfs)
    mbr[510] = 0x55
    mbr[511] = 0xAA
    return bytes(mbr)


def verify_fat32(part_path: Path) -> None:
    for checker, args in (
        ("/sbin/fsck_msdos", ["-n", str(part_path)]),
        ("fsck_msdos", ["-n", str(part_path)]),
        ("fsck.vfat", ["-n", str(part_path)]),
    ):
        exe = shutil.which(checker) if not os.path.isabs(checker) else (checker if os.access(checker, os.X_OK) else None)
        if exe:
            res = subprocess.run([exe, *args], capture_output=True, text=True)
            if res.returncode != 0:
                sys.stderr.write(f"ERROR: {exe} reported FAT32 errors:\n{res.stdout}\n{res.stderr}\n")
                sys.exit(1)
            print(f"[sdcard] FAT32 check passed ({os.path.basename(exe)})")
            return
    print("[sdcard] note: fsck_msdos/fsck.vfat not found; skipping FAT32 fsck")


def main() -> None:
    ap = argparse.ArgumentParser(description="Build a bootable MBR SD-card image (FAT32 bootfs + ext3 rootfs)")
    ap.add_argument("--bootfs-dir", required=True, type=Path, help="Upstream bootfs firmware/DTB directory")
    ap.add_argument("--kernel", required=True, type=Path, help="Kernel image path (e.g. kernel8.img)")
    ap.add_argument("--kernel-name", default="kernel8.img", help="Kernel filename inside bootfs")
    ap.add_argument("--bootfs-extra", nargs="*", default=[], help="Extra files to copy/override into bootfs root")
    ap.add_argument("--bootfs-mb", type=int, default=128, help="Partition 1 FAT32 size in MiB (default: 128)")
    ap.add_argument("--bootfs-label", default="bootfs", help="Partition 1 FAT32 volume label (default: bootfs)")
    ap.add_argument("--rootfs", required=True, type=Path, help="Partition 2 ext3 rootfs image path")
    ap.add_argument("--output", required=True, type=Path, help="Output raw SD-card .img path")
    args = ap.parse_args()

    if not args.bootfs_dir.is_dir():
        sys.exit(f"ERROR: bootfs dir not found: {args.bootfs_dir}")
    if not args.kernel.is_file():
        sys.exit(f"ERROR: kernel image not found: {args.kernel}")
    if not args.rootfs.is_file():
        sys.exit(f"ERROR: rootfs image not found: {args.rootfs}")

    rootfs_size = args.rootfs.stat().st_size
    if rootfs_size % SECTOR_SIZE != 0:
        sys.exit(f"ERROR: rootfs image size ({rootfs_size}) is not a multiple of {SECTOR_SIZE}")

    p1_sectors = args.bootfs_mb * 1024 * 1024 // SECTOR_SIZE
    p2_start = PART1_START_LBA + p1_sectors
    p2_sectors = rootfs_size // SECTOR_SIZE
    total_sectors = p2_start + p2_sectors

    with tempfile.TemporaryDirectory(prefix="ewok_sdcard_") as tmp:
        tmp_path = Path(tmp)
        boot_stage = tmp_path / "bootfs"
        boot_stage.mkdir()

        # Copy upstream bootfs firmware + DTBs
        for entry in args.bootfs_dir.iterdir():
            dst = boot_stage / entry.name
            if entry.is_dir():
                shutil.copytree(entry, dst)
            elif entry.is_file():
                shutil.copy2(entry, dst)

        # Copy kernel image
        shutil.copy2(args.kernel, boot_stage / args.kernel_name)

        # Apply board-specific bootfs overrides (e.g. boards/raspi-zero2w/config.txt)
        for extra in args.bootfs_extra:
            ep = Path(extra)
            if not ep.exists():
                sys.exit(f"ERROR: bootfs extra file not found: {ep}")
            if ep.is_dir():
                shutil.copytree(ep, boot_stage / ep.name, dirs_exist_ok=True)
            else:
                shutil.copy2(ep, boot_stage / ep.name)

        # Build FAT32 partition 1 image
        part1_img = tmp_path / "bootfs.fat32"
        fat32 = Fat32Builder(p1_sectors, PART1_START_LBA, args.bootfs_label)
        fat32.write_directory(boot_stage, parent_cluster=2, is_root=True)
        fat32.write_to_file(part1_img)
        verify_fat32(part1_img)

        # Assemble final MBR disk image
        args.output.parent.mkdir(parents=True, exist_ok=True)
        tmp_out = args.output.with_suffix(args.output.suffix + ".tmp")
        mbr = build_mbr(PART1_START_LBA, p1_sectors, p2_start, p2_sectors)

        with tmp_out.open("wb") as out_f:
            out_f.truncate(total_sectors * SECTOR_SIZE)
            out_f.seek(0)
            out_f.write(mbr)

            # Write Partition 1 (FAT32 bootfs)
            out_f.seek(PART1_START_LBA * SECTOR_SIZE)
            with part1_img.open("rb") as p1_f:
                shutil.copyfileobj(p1_f, out_f, length=4 * 1024 * 1024)

            # Write Partition 2 (ext3 rootfs)
            out_f.seek(p2_start * SECTOR_SIZE)
            with args.rootfs.open("rb") as p2_f:
                shutil.copyfileobj(p2_f, out_f, length=4 * 1024 * 1024)

        os.replace(tmp_out, args.output)

    boot_files = sorted(p.name for p in (args.bootfs_dir.iterdir()))
    print(
        f"[sdcard] built {args.output} "
        f"({total_sectors * SECTOR_SIZE / (1024 * 1024):.1f} MiB: "
        f"p1=FAT32 '{args.bootfs_label}' {args.bootfs_mb} MiB @ LBA {PART1_START_LBA}, "
        f"p2=ext3 {rootfs_size // (1024 * 1024)} MiB @ LBA {p2_start}, "
        f"kernel={args.kernel_name}, bootfs_entries={len(boot_files) + 1})"
    )


if __name__ == "__main__":
    main()
