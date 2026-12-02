#!/usr/bin/env python3
"""Pack the 32 KiB BIOS kernel profile as a raw boot disk."""
import struct
import sys
from pathlib import Path

SECTOR = 512
IMAGE_SECTORS = 2880
KERNEL_BASE = 0x1000
KERNEL_LIMIT = 0x7000
STACK_BYTES = 0x0800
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


def kernel_image(data: bytes) -> bytes:
    if data[:6] != b"\x7fELF\x01\x01":
        raise ValueError("tiny kernel must be little-endian ELF32")
    phoff = struct.unpack_from("<I", data, 28)[0]
    phentsize, phnum = struct.unpack_from("<HH", data, 42)
    loads = []
    for i in range(phnum):
        p_type, offset, _, paddr, filesz, memsz, _, _ = struct.unpack_from(
            "<IIIIIIII", data, phoff + i * phentsize
        )
        if p_type == 1 and memsz:
            loads.append((offset, paddr, filesz, memsz))
    if not loads:
        raise ValueError("tiny kernel ELF contains no loadable segments")
    base = min(item[1] for item in loads)
    end = max(paddr + memsz for _, paddr, _, memsz in loads)
    if base != KERNEL_BASE or end > KERNEL_LIMIT:
        raise ValueError(f"kernel RAM image 0x{base:x}..0x{end:x} exceeds the low-memory window")
    image = bytearray(end - base)
    for offset, paddr, filesz, _ in loads:
        if offset + filesz > len(data):
            raise ValueError("truncated tiny kernel ELF")
        image[paddr - base : paddr - base + filesz] = data[offset : offset + filesz]
    entry = struct.unpack_from("<I", data, 24)[0]
    if not base <= entry < end:
        raise ValueError("kernel entry is outside its loadable image")
    return bytes(image)


def patch_unique(blob: bytearray, marker: bytes, replacement: bytes) -> None:
    at = blob.find(marker)
    if at < 0 or blob.find(marker, at + 1) >= 0:
        raise ValueError("tiny loader sector-count marker is missing or duplicated")
    blob[at : at + len(replacement)] = replacement


def main() -> None:
    if len(sys.argv) != 4:
        raise SystemExit("usage: pack-tiny.py LOADER_ELF KERNEL_ELF OUTPUT_IMG")
    loader_path, kernel_path, output_path = map(Path, sys.argv[1:])
    boot = bytearray(section(loader_path.read_bytes(), ".boot"))
    if len(boot) != SECTOR or boot[510:512] != b"\x55\xaa":
        raise ValueError("tiny BIOS boot sector must be 512 bytes with the 55aa signature")
    kernel = kernel_image(kernel_path.read_bytes())
    sectors = (len(kernel) + SECTOR - 1) // SECTOR
    if not 1 <= sectors <= 48:
        raise ValueError(f"tiny kernel needs {sectors} sectors; low-memory window allows 48")
    patch_unique(boot, SECTOR_MARKER, struct.pack("<H", sectors))
    image = bytearray(IMAGE_SECTORS * SECTOR)
    image[:SECTOR] = boot
    image[SECTOR : SECTOR + len(kernel)] = kernel
    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_bytes(image)
    print(f"Tiny BIOS disk: {output_path} ({len(image)} bytes)")
    print(f"Kernel RAM image: {len(kernel)} bytes at 0x{KERNEL_BASE:04x}; {sectors} sectors")
    print(f"Reserved kernel stack: {STACK_BYTES} bytes; resident kernel plus stack: {len(kernel) + STACK_BYTES} bytes")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, struct.error) as error:
        print(f"AUNIVRA: TINY_PACK_ERROR: {error}", file=sys.stderr)
        raise SystemExit(1)
