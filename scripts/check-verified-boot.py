"""Check fail-closed UEFI policy and signed-kernel program allowlists in QEMU.

The allowlist tests deliberately use the development loader. A real signed
Secure Boot chain also requires enrolled firmware keys and is tested separately.
"""
import hashlib
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / "build/verified-boot-check"
TARGET = WORK / "target"
spec = importlib.util.spec_from_file_location("scheduler_checks", ROOT / "scripts/check-scheduler.py")
checks = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = checks
spec.loader.exec_module(checks)


def run(args, env=None):
    subprocess.run([str(arg) for arg in args], cwd=ROOT, env=env, check=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def build():
    WORK.mkdir(parents=True, exist_ok=True)
    run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "scripts/build-hybrid.ps1"])
    release = ROOT / "target/x86_64-unknown-none/release"
    for name, source in {
        "bios": release / "aunivra-loader-bios", "kernel-dev": release / "aunivra-kernel",
        "kernel32": ROOT / "target/i686-aunivra/release/aunivra-kernel",
        "loader-dev": ROOT / "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
        "net": release / "aunivra-net",
    }.items():
        shutil.copyfile(source, WORK / name)
    for binary, name in (("verified-program-test", "init"), ("scheduler-peer", "peer")):
        run(["cargo", "rustc", "--release", "-p", "aunivra-scheduler-test", "--bin", binary,
             "--target", "x86_64-unknown-none", "--target-dir", TARGET, "--",
             "-C", "relocation-model=static", "-C", "link-arg=-Tcrates/scheduler-test/linker.ld"])
        shutil.copyfile(TARGET / "x86_64-unknown-none/release" / binary, WORK / name)
    env = dict(os.environ, AUNIVRA_INIT_SHA256=digest(WORK / "init"),
               AUNIVRA_SHELL_SHA256=digest(WORK / "peer"), AUNIVRA_NET_SHA256=digest(WORK / "net"))
    run(["cargo", "rustc", "--release", "-p", "aunivra-kernel", "--target", "x86_64-unknown-none",
         "--target-dir", TARGET, "--features", "verified-boot", "--", "-C", "relocation-model=static",
         "-C", "link-arg=-Tcrates/kernel/linker.ld"], env)
    kernel = TARGET / "x86_64-unknown-none/release/aunivra-kernel"
    shutil.copyfile(kernel, WORK / "kernel-verified")
    env["AUNIVRA_KERNEL_SHA256"] = digest(WORK / "kernel-verified")
    run(["cargo", "build", "--release", "-p", "aunivra-loader-uefi", "--target", "x86_64-unknown-uefi",
         "--target-dir", TARGET, "--features", "verified-boot"], env)
    shutil.copyfile(TARGET / "x86_64-unknown-uefi/release/aunivra-loader-uefi.efi", WORK / "loader-verified")
    for name in ("init", "peer"):
        data = bytearray((WORK / name).read_bytes())
        data[-1] ^= 1
        (WORK / (name + "-tampered")).write_bytes(data)


def pack(name, loader, init):
    run([sys.executable, "scripts/pack-hybrid.py", "--loader", WORK / "bios",
         "--kernel64", WORK / "kernel-dev", "--kernel32", WORK / "kernel32",
         "--uefi-loader", WORK / loader, "--kernel-elf", WORK / "kernel-verified",
         "--user-elf", WORK / init, "--extra-file", f"SHELL.ELF={WORK / 'peer'}",
         "--extra-file", f"BAD.ELF={WORK / 'peer-tampered'}", "--extra-file", f"NET.ELF={WORK / 'net'}",
         "--uefi-only", "--output", WORK / (name + ".img")])


def check(name, expected, forbidden=(), extra_devices=(), label=None):
    label = label or name
    with checks.boot.Machine("uefi", str(WORK / (name + ".img")), f"verified-{label}-{os.getpid()}",
                             checks.QEMU, checks.OVMF, memory_mb=128, extra_devices=extra_devices) as vm:
        vm.wait(lambda: expected in vm.serial() or any(word in vm.serial() for word in forbidden))
        log = vm.serial()
        assert expected in log and not any(word in log for word in forbidden), log[-4000:]
    print("PASS", label, flush=True)


if __name__ == "__main__":
    build()
    pack("firmware-disabled", "loader-verified", "init")
    pack("allowed", "loader-dev", "init")
    pack("tampered-init", "loader-dev", "init-tampered")
    check("firmware-disabled", "SECURE_BOOT_REQUIRED", ("KERNEL_AUTHENTICATED", "KERNEL_ENTRY"))
    check("allowed", "VERIFIED_PROGRAMS_PASS", ("AUNIVRA: PANIC", "USER_FAULT"))
    check("tampered-init", "INIT_AUTHENTICATION_FAILED", ("USER_PROCESS_ENTER", "AUNIVRA: PANIC"))
    check("allowed", "NX_REQUIRED", ("USER_PROCESS_ENTER", "AUNIVRA: PANIC"),
          extra_devices=("-cpu", "qemu64,-nx"), label="nx-required")
