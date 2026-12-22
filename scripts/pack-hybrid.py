#!/usr/bin/env python3
"""Pack one BIOS/UEFI raw disk image with an MBR and FAT16 EFI partition."""
import argparse
import importlib.util
import math
import struct
import sys
import zlib
from dataclasses import dataclass, field
from pathlib import Path

SECTOR = 512
BIOS_PARTITION_LBA = 2048
FAT_PARTITION_SECTORS = 28672  # 14 MiB; with the 1 MiB prefix, the image is 15 MiB.
SECTORS_PER_CLUSTER = 4
ROOT_ENTRIES = 512
FAT_DATE = 0x5D71  # 2026-11-17
DATA_SLOT_SECTORS = 2049


def empty_data_header():
    header = bytearray(SECTOR)
    header[:8] = b"AUNIDSK1"
    struct.pack_into("<I", header, 8, 1)
    struct.pack_into("<QII", header, 16, 1, 0, 0)
    struct.pack_into("<I", header, 32, zlib.crc32(header[:32]))
    return header

spec = importlib.util.spec_from_file_location(
    "pack_bios", Path(__file__).with_name("pack-bios.py")
)
if spec is None or spec.loader is None:
    raise RuntimeError("cannot load BIOS image packing helpers")
bios = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = bios
spec.loader.exec_module(bios)


@dataclass
class Node:
    name: str
    data: bytes | None = None
    children: list["Node"] = field(default_factory=list)
    clusters: list[int] = field(default_factory=list)

    @property
    def is_dir(self) -> bool:
        return self.data is None


def fat16_layout(total_sectors: int):
    root_sectors = math.ceil(ROOT_ENTRIES * 32 / SECTOR)
    fat_sectors = 1
    while True:
        data_sectors = total_sectors - 1 - 2 * fat_sectors - root_sectors
        clusters = data_sectors // SECTORS_PER_CLUSTER
        needed = math.ceil((clusters + 2) * 2 / SECTOR)
        if needed == fat_sectors:
            break
        fat_sectors = needed
    if not 4085 <= clusters < 65525:
        raise ValueError(f"FAT16 cluster count out of range: {clusters}")
    return root_sectors, fat_sectors, clusters


def short_name(name: str) -> bytes:
    if name == ".":
        return b".          "
    if name == "..":
        return b"..         "
    base, dot, extension = name.partition(".")
    base = base.upper()
    extension = extension.upper() if dot else ""
    if not base or len(base) > 8 or len(extension) > 3:
        raise ValueError(f"not an 8.3 FAT name: {name}")
    allowed = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$~!#%&-{}()@'`"
    if any(character not in allowed for character in base + extension):
        raise ValueError(f"unsupported FAT name character: {name}")
    return base.encode("ascii").ljust(8, b" ") + extension.encode("ascii").ljust(3, b" ")


def directory_entry(name: str, node: Node, attributes: int) -> bytes:
    entry = bytearray(32)
    entry[:11] = short_name(name)
    entry[11] = attributes
    entry[14:16] = struct.pack("<H", 0)
    entry[16:18] = struct.pack("<H", FAT_DATE)
    entry[18:20] = struct.pack("<H", FAT_DATE)
    entry[20:22] = struct.pack("<H", 0)
    entry[22:24] = struct.pack("<H", 0)
    entry[24:26] = struct.pack("<H", FAT_DATE)
    entry[26:28] = struct.pack("<H", node.clusters[0] if node.clusters else 0)
    entry[28:32] = struct.pack("<I", len(node.data) if node.data is not None else 0)
    return bytes(entry)


def make_fat16(files: dict[str, bytes], total_sectors: int) -> bytes:
    root_sectors, fat_sectors, cluster_count = fat16_layout(total_sectors)
    cluster_bytes = SECTOR * SECTORS_PER_CLUSTER
    next_cluster = 2
    fat = [0xFFF8, 0xFFFF] + [0] * cluster_count
    cluster_data: dict[int, bytes] = {}

    root = Node("")
    efi = Node("EFI")
    efi_boot = Node("BOOT")
    aunivra = Node("AUNIVRA")
    efi.children.append(efi_boot)
    root.children.extend([efi, aunivra])
    efi_boot.children.append(Node("BOOTX64.EFI", files["EFI/BOOT/BOOTX64.EFI"]))
    aunivra.children.append(Node("KERNEL64.ELF", files["AUNIVRA/KERNEL64.ELF"]))
    if "AUNIVRA/INIT.ELF" in files:
        aunivra.children.append(Node("INIT.ELF", files["AUNIVRA/INIT.ELF"]))
    if "AUNIVRA/SHELL.ELF" in files:
        aunivra.children.append(Node("SHELL.ELF", files["AUNIVRA/SHELL.ELF"]))
    for path, data in files.items():
        if path.startswith("AUNIVRA/") and path.rsplit("/", 1)[-1] not in {
            "KERNEL64.ELF", "INIT.ELF", "SHELL.ELF"
        }:
            aunivra.children.append(Node(path.rsplit("/", 1)[-1], data))

    def allocate(node: Node):
        nonlocal next_cluster
        if node.is_dir:
            count = 1
        else:
            count = max(1, math.ceil(len(node.data or b"") / cluster_bytes))
        if next_cluster + count - 2 > cluster_count:
            raise ValueError("EFI files do not fit in the FAT16 partition")
        node.clusters = list(range(next_cluster, next_cluster + count))
        next_cluster += count
        for index, cluster in enumerate(node.clusters):
            fat[cluster] = node.clusters[index + 1] if index + 1 < count else 0xFFFF
        if not node.is_dir:
            payload = node.data or b""
            for index, cluster in enumerate(node.clusters):
                start = index * cluster_bytes
                cluster_data[cluster] = payload[start:start + cluster_bytes].ljust(cluster_bytes, b"\0")
        else:
            for child in node.children:
                allocate(child)

    allocate(root)

    def dir_payload(node: Node, parent_cluster: int) -> bytes:
        entries = []
        if node is not root:
            entries.append(directory_entry(".", node, 0x10))
            parent = Node("..", data=b"")
            parent.clusters = [parent_cluster] if parent_cluster else []
            entries.append(directory_entry("..", parent, 0x10))
        for child in node.children:
            entries.append(directory_entry(child.name, child, 0x10 if child.is_dir else 0x20))
        return b"".join(entries).ljust(cluster_bytes, b"\0")

    # Root directory is the fixed FAT16 root table; child directories occupy one cluster.
    for child in root.children:
        cluster_data[child.clusters[0]] = dir_payload(child, 0)
        for nested in child.children:
            if nested.is_dir:
                cluster_data[nested.clusters[0]] = dir_payload(nested, child.clusters[0])

    volume = bytearray(total_sectors * SECTOR)
    boot = bytearray(SECTOR)
    boot[:3] = b"\xeb\x3c\x90"
    boot[3:11] = b"AUNIVRA "
    struct.pack_into("<HBHBHHBHHHII", boot, 11,
                     SECTOR, SECTORS_PER_CLUSTER, 1, 2, ROOT_ENTRIES,
                     0, 0xF8, fat_sectors, 63, 255, BIOS_PARTITION_LBA, total_sectors)
    boot[36] = 0x80
    boot[38] = 0x29
    struct.pack_into("<I", boot, 39, 0xA0111711)
    boot[43:54] = b"AUNIVRA    "
    boot[54:62] = b"FAT16   "
    boot[510:512] = b"\x55\xaa"
    volume[:SECTOR] = boot

    fat_offset = SECTOR
    fat_bytes = bytearray(fat_sectors * SECTOR)
    for index, value in enumerate(fat):
        struct.pack_into("<H", fat_bytes, index * 2, value)
    volume[fat_offset:fat_offset + len(fat_bytes)] = fat_bytes
    second_fat = fat_offset + len(fat_bytes)
    volume[second_fat:second_fat + len(fat_bytes)] = fat_bytes

    root_offset = (1 + 2 * fat_sectors) * SECTOR
    volume[root_offset:root_offset + 32] = directory_entry("AUNIVRA", root.children[1], 0x10)
    volume[root_offset + 32:root_offset + 64] = directory_entry("EFI", root.children[0], 0x10)
    data_offset = (1 + 2 * fat_sectors + root_sectors) * SECTOR
    for cluster, payload in cluster_data.items():
        offset = data_offset + (cluster - 2) * cluster_bytes
        volume[offset:offset + cluster_bytes] = payload
    return bytes(volume)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--loader", type=Path, required=True)
    parser.add_argument("--kernel64", type=Path, required=True)
    parser.add_argument("--kernel32", type=Path, required=True)
    parser.add_argument("--uefi-loader", type=Path, required=True)
    parser.add_argument("--kernel-elf", type=Path, required=True)
    parser.add_argument("--user-elf", type=Path)
    parser.add_argument("--extra-file", action="append", default=[], metavar="NAME=PATH",
                        help="add a short-name file inside the AUNIVRA directory")
    parser.add_argument("--omit-user", action="store_true")
    parser.add_argument("--data-volume", action="store_true",
                        help="append a formatted Aunivra persistent data partition")
    parser.add_argument("--uefi-only", action="store_true",
                        help="remove legacy boot code and the active flag for verified UEFI images")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()

    loader = bios.elf_sections(args.loader.read_bytes())
    boot = bytearray(loader[".boot"])
    stage2 = bytearray(loader[".stage2"])
    if len(boot) != SECTOR or boot[510:512] != b"\x55\xaa":
        raise ValueError("BIOS MBR must be exactly 512 bytes and end in 55 aa")
    if boot[446:510] != bytes(64):
        raise ValueError("BIOS boot code must leave the MBR partition table empty")
    if len(stage2) > bios.STAGE2_SECTORS * SECTOR:
        raise ValueError("stage 2 exceeds its reserved disk sectors")

    kernel64, entry64 = bios.flatten_kernel64(args.kernel64.read_bytes())
    kernel32, entry32 = bios.flatten_kernel32(args.kernel32.read_bytes())
    sectors64 = math.ceil(len(kernel64) / SECTOR)
    sectors32 = math.ceil(len(kernel32) / SECTOR)
    for label, count in (("64-bit", sectors64), ("32-bit", sectors32)):
        if not count or count * SECTOR > bios.MAX_STAGED_KERNEL_BYTES:
            raise ValueError(f"{label} kernel exceeds the BIOS loader's staging buffer")
    lba64 = bios.KERNEL_LBA
    lba32 = lba64 + sectors64
    bios.patch_unique(stage2, b"\x43\x53", struct.pack("<H", sectors64), "64-bit sector count")
    bios.patch_unique(stage2, b"\x33\x53", struct.pack("<H", sectors32), "32-bit sector count")
    bios.patch_unique(stage2, b"\x41\x55\x4e\x41\x42\x4c\x34\x36", struct.pack("<Q", lba64), "64-bit kernel LBA")
    bios.patch_unique(stage2, b"\x41\x55\x4e\x41\x42\x4c\x32\x33", struct.pack("<Q", lba32), "32-bit kernel LBA")
    bios.patch_unique(stage2, b"\x5a\x49\x53\x4b", struct.pack("<I", len(kernel64)), "64-bit kernel size")
    bios.patch_unique(stage2, b"\x4b\x53\x32\x33", struct.pack("<I", len(kernel32)), "32-bit kernel size")
    bios.patch_unique(stage2, b"\x41\x42\x59\x52\x54\x4e\x45\x4b", struct.pack("<Q", entry64), "64-bit kernel entry")
    bios.patch_unique(stage2, b"\x41\x59\x52\x45\x4e\x54\x32\x33", struct.pack("<Q", entry32), "32-bit kernel entry")

    total_sectors = BIOS_PARTITION_LBA + FAT_PARTITION_SECTORS
    data_start = total_sectors
    if args.data_volume:
        total_sectors += 2 * DATA_SLOT_SECTORS
    image = bytearray(total_sectors * SECTOR)
    image[:SECTOR] = boot
    image[SECTOR:SECTOR + len(stage2)] = stage2
    image[lba64 * SECTOR:lba64 * SECTOR + len(kernel64)] = kernel64
    image[lba32 * SECTOR:lba32 * SECTOR + len(kernel32)] = kernel32

    partition_entry = bytearray(16)
    partition_entry[0] = 0x80
    partition_entry[1:4] = b"\xfe\xff\xff"
    partition_entry[4] = 0xEF  # EFI System Partition on an MBR disk.
    partition_entry[5:8] = b"\xfe\xff\xff"
    struct.pack_into("<II", partition_entry, 8, BIOS_PARTITION_LBA, FAT_PARTITION_SECTORS)
    image[446:462] = partition_entry
    if args.uefi_only:
        image[:446] = bytes(446)
        image[446] = 0
    if args.data_volume:
        data_entry = bytearray(16)
        data_entry[1:4] = b"\xfe\xff\xff"
        data_entry[4] = 0xda
        data_entry[5:8] = b"\xfe\xff\xff"
        struct.pack_into("<II", data_entry, 8, data_start, 2 * DATA_SLOT_SECTORS)
        image[462:478] = data_entry
        image[data_start * SECTOR:(data_start + 1) * SECTOR] = empty_data_header()

    fat_files = {
        "EFI/BOOT/BOOTX64.EFI": args.uefi_loader.read_bytes(),
        "AUNIVRA/KERNEL64.ELF": args.kernel_elf.read_bytes(),
    }
    if args.user_elf and not args.omit_user:
        fat_files["AUNIVRA/INIT.ELF"] = args.user_elf.read_bytes()
    elif not args.omit_user:
        raise ValueError("--user-elf is required unless --omit-user is set")
    for item in args.extra_file:
        name, separator, source = item.partition("=")
        if not separator or not source or "/" in name or "\\" in name:
            raise ValueError(f"invalid extra file, expected NAME=PATH: {item}")
        short_name(name)
        key = f"AUNIVRA/{name}"
        if key in fat_files:
            raise ValueError(f"duplicate FAT path: {key}")
        fat_files[key] = Path(source).read_bytes()
    fat_volume = make_fat16(fat_files, FAT_PARTITION_SECTORS)
    partition_offset = BIOS_PARTITION_LBA * SECTOR
    image[partition_offset:partition_offset + len(fat_volume)] = fat_volume

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_bytes(image)
    print(f"Hybrid disk: {args.output} ({len(image)} bytes)")
    print(f"BIOS: stage 2 LBA 1, kernels LBA {lba64} and {lba32}; boot code uses MBR sector 0")
    print(f"UEFI: FAT16 EFI System Partition at LBA {BIOS_PARTITION_LBA}, {FAT_PARTITION_SECTORS} sectors")


if __name__ == "__main__":
    try:
        main()
    except OSError as error:
        print(f"AUNIVRA: HYBRID_PACK_ERROR=0xB100 INPUT_IO: {error}", file=sys.stderr)
        raise SystemExit(1)
    except (ValueError, struct.error) as error:
        print(f"AUNIVRA: HYBRID_PACK_ERROR=0xB101 IMAGE_LAYOUT: {error}", file=sys.stderr)
        raise SystemExit(1)
