"""Inspect effective kernel page permissions in BIOS and UEFI QEMU guests."""
import argparse
import importlib.util
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("boot_checks", ROOT / "scripts/check-boot.py")
boot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(boot)
PAGE = 4096


def segments(kernel):
    data = kernel.read_bytes()
    if data[:6] != b"\x7fELF\x02\x01":
        raise ValueError("expected a little-endian ELF64 kernel")
    offset = struct.unpack_from("<Q", data, 32)[0]
    size, count = struct.unpack_from("<HH", data, 54)
    result = []
    for i in range(count):
        kind, flags, _, address, _, _, length, _ = struct.unpack_from("<IIQQQQQQ", data, offset + i * size)
        if kind == 1 and length:
            result.append((address, length, flags))
    if len(result) != 3:
        raise ValueError("expected text, read-only data and writable data segments")
    return result


def mappings(text):
    result = {}
    for line in text.splitlines():
        match = re.fullmatch(r"([0-9a-f]+): ([0-9a-f]+) (\S+)\s*", line)
        if match:
            virtual, physical, flags = match.groups()
            result[int(virtual, 16)] = (int(physical, 16), flags)
    return result


def verify(vm, loads, nx):
    marker = "KERNEL_PROTECTION_READY" if nx else "KERNEL_PROTECTION_DEGRADED"
    vm.wait(lambda: marker in vm.serial())
    registers = vm.hmp("info registers")
    cr0 = int(re.search(r"CR0=([0-9a-f]+)", registers)[1], 16)
    efer = int(re.search(r"EFER=([0-9a-f]+)", registers)[1], 16)
    assert cr0 & (1 << 16), "supervisor write protection is disabled"
    assert bool(efer & (1 << 11)) == nx, "unexpected NX enable state"
    pages = mappings(vm.hmp("info tlb"))
    sealed = set()
    writable_data = False
    for address, length, elf_flags in loads:
        for page in range(address & -PAGE, (address + length + PAGE - 1) & -PAGE, PAGE):
            assert page in pages, f"missing kernel page {page:x}"
            physical, flags = pages[page]
            assert "U" not in flags, f"user-accessible kernel page {page:x}"
            if not elf_flags & 2:
                assert "W" not in flags, f"writable read-only page {page:x}"
            if "W" not in flags:
                sealed.add(physical)
            if elf_flags & 2:
                writable_data |= "W" in flags
            if nx:
                # QEMU's x86 TLB display uses X for the NX bit.
                assert ("X" in flags) == (not bool(elf_flags & 1)), f"incorrect NX at {page:x}"
    assert writable_data, "kernel data has no writable pages"
    for virtual, (physical, flags) in pages.items():
        assert physical not in sealed or "W" not in flags, f"writable alias at {virtual:x}"
    stack = 0xffffffff80000000
    assert stack - 9 * PAGE not in pages, "boot stack guard is mapped"
    for page in range(stack - 8 * PAGE, stack, PAGE):
        assert page in pages and "W" in pages[page][1], f"boot stack page missing or read-only {page:x}"
        if nx:
            assert "X" in pages[page][1], f"executable boot stack page {page:x}"


def verify_thread_stack(vm, nx):
    vm.wait(lambda: "NMI_TEST_WAIT" in vm.serial())
    vm.qmp("stop")
    registers = vm.hmp("info registers")
    tss = int(re.search(r"TR\s*=\s*[0-9a-f]+\s+([0-9a-f]+)", registers)[1], 16)
    rsp = vm.hmp(f"x /2wx {tss + 4:#x}")
    words = re.search(r":\s*0x([0-9a-f]+)\s+0x([0-9a-f]+)", rsp)
    assert words, rsp
    top = int(words[1], 16) | int(words[2], 16) << 32
    assert top % PAGE == 0 and top > 0xffffff0000000000, f"invalid RSP0 {top:x}"
    pages = mappings(vm.hmp("info tlb"))
    assert top - 3 * PAGE not in pages, "thread stack guard is mapped"
    for page in range(top - 2 * PAGE, top, PAGE):
        assert page in pages and "W" in pages[page][1], f"missing thread stack page {page:x}"
        if nx:
            assert "X" in pages[page][1], f"executable thread stack page {page:x}"


def build_images():
    subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                    "scripts/build-hybrid.ps1"], cwd=ROOT, check=True)
    target = "target/x86_64-unknown-none/release/"
    subprocess.run(["cargo", "rustc", "--release", "-p", "aunivra-scheduler-test", "--bin", "nmi",
                    "--target", "x86_64-unknown-none", "--", "-C", "relocation-model=static",
                    "-C", "link-arg=-Tcrates/scheduler-test/linker.ld"], cwd=ROOT, check=True)
    subprocess.run([sys.executable, "scripts/pack-hybrid.py", "--loader", target + "aunivra-loader-bios",
                    "--kernel64", target + "aunivra-kernel", "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                    "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                    "--kernel-elf", target + "aunivra-kernel", "--user-elf", target + "nmi",
                    "--output", "build/aunivra-protection-test.img"], cwd=ROOT, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("--image", type=Path, default=ROOT / "build/aunivra-hybrid.img")
    parser.add_argument("--stack-image", type=Path, default=ROOT / "build/aunivra-protection-test.img")
    parser.add_argument("--kernel", type=Path, default=ROOT / "target/x86_64-unknown-none/release/aunivra-kernel")
    args = parser.parse_args()
    if not args.no_build:
        build_images()
    loads = segments(args.kernel)
    qemu = shutil.which("qemu-system-x86_64") or boot.QEMU_DIR / "bin/qemu-system-x86_64.exe"
    ovmf = boot.QEMU_DIR / "share/qemu/edk2-x86_64-code.fd"
    for mode, nx in (("max", True), ("uefi", True), ("qemu64,-nx", False)):
        with boot.Machine(mode, str(args.image.resolve()), f"protection-{mode}", qemu, ovmf, memory_mb=128) as vm:
            verify(vm, loads, nx)
        with boot.Machine(mode, str(args.stack_image.resolve()), f"protection-stack-{mode}", qemu, ovmf, memory_mb=128) as vm:
            verify_thread_stack(vm, nx)
        print(f"PASS kernel page permissions {mode}", flush=True)


if __name__ == "__main__":
    main()
