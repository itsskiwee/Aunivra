"""Check ring-3 instruction restrictions and a kernel stack guard in QEMU."""
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("boundary_boot", ROOT / "scripts/check-boot.py")
boot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(boot)
spec = importlib.util.spec_from_file_location("boundary_elf", ROOT / "scripts/make-user-elf.py")
elf = importlib.util.module_from_spec(spec)
spec.loader.exec_module(elf)

INSTRUCTIONS = {
    "cli": bytes.fromhex("fa"),
    "sti": bytes.fromhex("fb"),
    "hlt": bytes.fromhex("f4"),
    "port-in": bytes.fromhex("66 ba 80 00 ec"),
    "port-out": bytes.fromhex("66 ba 80 00 ee"),
    "read-cr0": bytes.fromhex("0f 20 c0"),
    "lgdt": bytes.fromhex("0f 01 14 24"),
    "lidt": bytes.fromhex("0f 01 1c 24"),
    "rdmsr": bytes.fromhex("0f 32"),
    "interrupt": bytes.fromhex("cd 20"),
}


def run(args):
    subprocess.run([str(a) for a in args], cwd=ROOT, check=True)


def pack(work, name, kernel, user):
    target = ROOT / "target/x86_64-unknown-none/release"
    run([sys.executable, "scripts/pack-hybrid.py", "--loader", target / "aunivra-loader-bios",
         "--kernel64", kernel, "--kernel32", ROOT / "target/i686-aunivra/release/aunivra-kernel",
         "--uefi-loader", ROOT / "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
         "--kernel-elf", kernel, "--user-elf", user, "--output", work / (name + ".img")])


def main():
    run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "scripts/build-hybrid.ps1"])
    target = ROOT / "target/x86_64-unknown-none/release"
    kernel = target / "aunivra-kernel"
    stack_target = ROOT / "build/security-boundaries-target"
    run(["cargo", "rustc", "--release", "-p", "aunivra-kernel", "--target", "x86_64-unknown-none",
         "--target-dir", stack_target, "--features", "test-kernel-stack", "--",
         "-C", "relocation-model=static", "-C", "link-arg=-Tcrates/kernel/linker.ld"])
    stack_kernel = stack_target / "x86_64-unknown-none/release/aunivra-kernel"
    qemu = shutil.which("qemu-system-x86_64") or boot.QEMU_DIR / "bin/qemu-system-x86_64.exe"
    ovmf = os.environ.get("AUNIVRA_OVMF_CODE") or boot.QEMU_DIR / "share/qemu/edk2-x86_64-code.fd"
    with tempfile.TemporaryDirectory(prefix="security-boundaries-", dir=ROOT / "build") as temporary:
        work = Path(temporary)
        normal_user = work / "normal.elf"
        normal_user.write_bytes(elf.build())
        pack(work, "stack", stack_kernel, normal_user)
        for name, instruction in INSTRUCTIONS.items():
            image = bytearray(elf.build())
            image[elf.PAGE:elf.PAGE + len(instruction)] = instruction
            user = work / (name + ".elf")
            user.write_bytes(image)
            pack(work, name, kernel, user)
        for mode in ("max", "uefi"):
            with boot.Machine(mode, str(work / "stack.img"), f"stack-guard-{mode}", qemu, ovmf) as vm:
                vm.wait(lambda: "AUNIVRA: EXCEPTION vector=0x0000000000000008" in vm.serial())
                assert "KERNEL_STACK_GUARD_TEST" in vm.serial(), vm.serial()
                assert "AUNIVRA: PANIC" not in vm.serial(), vm.serial()
            print("PASS kernel stack guard", mode, flush=True)
            for name in INSTRUCTIONS:
                with boot.Machine(mode, str(work / (name + ".img")), f"privilege-{name}-{mode}", qemu, ovmf) as vm:
                    vm.wait(lambda: "AUNIVRA: USER_MEMORY_RECLAIMED" in vm.serial())
                    log = vm.serial()
                    assert "AUNIVRA: USER_FAULT vector=0x000000000000000d" in log, (name, log[-4000:])
                    assert "AUNIVRA: PANIC" not in log and "AUNIVRA: EXCEPTION" not in log, (name, log[-4000:])
                print("PASS", name, mode, flush=True)


if __name__ == "__main__":
    main()
