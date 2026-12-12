#!/usr/bin/env python3
"""Pack the text kernel as a reset ROM and a legacy IDE boot disk."""
import argparse
import io
import re
import tarfile
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SECTOR = 512
IMAGE_SECTORS = 128
KERNEL_BASE = 0x1000
KERNEL_LIMIT = 0x7000
STACK_BYTES = 0x0800
RAM = 128 * 1024
SECTOR_MARKER = b"SK"


def section(data: bytes, wanted: str) -> bytes:
    if data[:6] != b"\x7fELF\x02\x01":
        raise ValueError("tiny loader must be little-endian ELF64")
    shoff = struct.unpack_from("<Q", data, 40)[0]
    shentsize, shnum, shstrndx = struct.unpack_from("<HHH", data, 58)
    headers = [
        struct.unpack_from("<IIQQQQIIQQ", data, shoff + i * shentsize)
        for i in range(shnum)
    ]
    names_header = headers[shstrndx]
    names = data[names_header[4] : names_header[4] + names_header[5]]
    for header in headers:
        start = header[0]
        end = names.find(b"\0", start)
        if names[start:end].decode("ascii") == wanted:
            offset, size = header[4], header[5]
            return data[offset : offset + size]
    raise ValueError(f"missing {wanted} section")


def kernel_image(data: bytes) -> tuple[bytes, int]:
    if data[:6] != b"\x7fELF\x01\x01":
        raise ValueError("tiny kernel must be little-endian ELF32")
    phoff = struct.unpack_from("<I", data, 28)[0]
    phentsize, phnum = struct.unpack_from("<HH", data, 42)
    loads = []
    for i in range(phnum):
        p_type, offset, vaddr, paddr, filesz, memsz, _, _ = struct.unpack_from(
            "<IIIIIIII", data, phoff + i * phentsize
        )
        if p_type == 1 and (memsz or filesz):
            if filesz > memsz or vaddr != paddr:
                raise ValueError("invalid segment size or address")
            loads.append((offset, paddr, filesz, memsz))
    if not loads:
        raise ValueError("tiny kernel ELF contains no loadable segments")
    base = min(item[1] for item in loads)
    end = max(paddr + memsz for _, paddr, _, memsz in loads)
    if base != KERNEL_BASE or end > KERNEL_LIMIT:
        raise ValueError(f"kernel RAM image 0x{base:x}..0x{end:x} exceeds the low-memory window")
    image = bytearray(end - base)
    previous_end = base
    for offset, paddr, filesz, memsz in sorted(loads, key=lambda x: x[1]):
        if paddr < previous_end:
            raise ValueError("overlapping kernel segments")
        previous_end = paddr + memsz
        if offset + filesz > len(data):
            raise ValueError("truncated tiny kernel ELF")
        image[paddr - base : paddr - base + filesz] = data[offset : offset + filesz]
    entry = struct.unpack_from("<I", data, 24)[0]
    if entry != base or not any(p == base and f for _, p, f, _ in loads):
        raise ValueError("kernel entry must start at 0x1000")
    return bytes(image), sum(m - f for _, _, f, m in loads)


def patch_unique(blob: bytearray, marker: bytes, replacement: bytes) -> None:
    at = blob.find(marker)
    if at < 0 or blob.find(marker, at + 1) >= 0:
        raise ValueError("tiny loader sector-count marker is missing or duplicated")
    blob[at : at + len(replacement)] = replacement


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("loader", type=Path)
    parser.add_argument("kernel", type=Path)
    parser.add_argument("image", type=Path)
    parser.add_argument("--programs", type=Path)
    parser.add_argument("--add", type=Path, action="append", default=[])
    args = parser.parse_args()
    output_path = args.image
    loader = args.loader.read_bytes()
    boot = bytearray(section(loader, ".boot"))
    if len(boot) != SECTOR or boot[510:512] != b"\x55\xaa":
        raise ValueError("tiny BIOS boot sector must be 512 bytes with the 55aa signature")
    kernel, bss = kernel_image(args.kernel.read_bytes())
    sectors = (len(kernel) + SECTOR - 1) // SECTOR
    if not 1 <= sectors <= 48:
        raise ValueError(f"tiny kernel needs {sectors} sectors; low-memory window allows 48")
    patch_unique(boot, SECTOR_MARKER, struct.pack("<H", sectors))
    image = bytearray(IMAGE_SECTORS * SECTOR)
    image[:SECTOR] = boot
    image[SECTOR : SECTOR + len(kernel)] = kernel
    files = {
        "readme.txt": b"Aunivra read-only boot volume\nUse ls and cat NAME to read text files.\n",
        "license.txt": (ROOT / "LICENSE-MIT").read_bytes(),
    }

    def add(name, path):
        name = name.lower()
        if not re.fullmatch(r"[a-z0-9_-][a-z0-9._-]{0,31}", name) or name in files:
            raise ValueError(f"invalid or duplicate file name: {name}")
        if path.stat().st_size > 32768:
            raise ValueError(f"boot file exceeds 32768 bytes: {name}")
        files[name] = path.read_bytes()

    if args.programs:
        # Use source names so removing an app never leaves a stale binary on disk.
        for source in sorted((ROOT / "crates/tiny-abi/src/bin").glob("*.rs")):
            add(source.stem + ".elf", args.programs / source.stem)
        message = b"Hello from ring 3"
        # mov eax, message; mov edx, length; int 0x30
        files["hello.bin"] = struct.pack("<BIBIBB", 0xb8, 0x800c, 0xba, len(message), 0xcd, 0x30) + message
    for path in args.add:
        add(path.name, path)
    if len(files) > 32:
        raise ValueError("volume limit: 32 files")
    volume = io.BytesIO()
    with tarfile.open(fileobj=volume, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        for name, data in files.items():
            if len(data) > 32768:
                raise ValueError("boot file exceeds 32768 bytes")
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    start = 49 * SECTOR
    # Keep the two zero sectors, discard tarfile's optional 10 KiB record padding.
    if start + tar.offset > len(image):
        raise ValueError("files exceed the boot volume")
    image[start:start + tar.offset] = volume.getvalue()[:tar.offset]
    stub = section(loader, ".rom")
    ram_end = RAM if args.programs else 0x7e00
    if not 0 < len(stub) <= SECTOR or ram_end > RAM or KERNEL_LIMIT + STACK_BYTES > 0x7c00:
        raise ValueError("invalid ROM or RAM layout")
    rom = bytearray(65536)
    rom[:len(stub)] = stub
    rom[SECTOR:(2 + sectors)*SECTOR] = image[:(1 + sectors)*SECTOR]
    rom[-16:-11] = b"\xea\x00\x00\x00\xf0"  # reset vector to f000:0000
    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_bytes(image)
    output_path.with_suffix(".rom").write_bytes(rom)
    peak = sectors * SECTOR + STACK_BYTES + SECTOR
    # Two paging pages, then all RAM from 0xb000 including task metadata.
    runtime = peak + (RAM - 0x9000 if args.programs else 0)
    print(f"Kernel {len(kernel)} B including {bss} B zero fill, {sectors} sectors")
    print(f"ROM boot {peak} B, runtime reserve {runtime} B (includes {STACK_BYTES} B stack and 512 B loader/GDT)")
    print(f"Default profile RAM end {ram_end:#x}, budget {RAM} B. BIOS firmware use excluded.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, struct.error) as error:
        print(f"AUNIVRA: TINY_PACK_ERROR: {error}", file=sys.stderr)
        raise SystemExit(1)
