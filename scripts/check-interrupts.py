"""Inject real QEMU NMIs while a ring-3 program is executing."""
import argparse
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("scheduler_checks", ROOT / "scripts/check-scheduler.py")
checks = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = checks
spec.loader.exec_module(checks)


def build():
    subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                    "scripts/build-hybrid.ps1"], cwd=ROOT, check=True)
    subprocess.run(["cargo", "rustc", "--release", "-p", "aunivra-scheduler-test", "--bin", "nmi",
                    "--target", "x86_64-unknown-none", "--", "-C", "relocation-model=static",
                    "-C", "link-arg=-Tcrates/scheduler-test/linker.ld"], cwd=ROOT, check=True)
    target = "target/x86_64-unknown-none/release/"
    subprocess.run([sys.executable, "scripts/pack-hybrid.py", "--loader", target + "aunivra-loader-bios",
                    "--kernel64", target + "aunivra-kernel", "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                    "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                    "--kernel-elf", target + "aunivra-kernel", "--user-elf", target + "nmi",
                    "--output", "build/aunivra-nmi-test.img"], cwd=ROOT, check=True)
    subprocess.run(["cargo", "rustc", "--release", "-p", "aunivra-kernel", "--target", "x86_64-unknown-none",
                    "--target-dir", "build/machine-check-target", "--features", "test-machine-check", "--",
                    "-C", "relocation-model=static", "-C", "link-arg=-Tcrates/kernel/linker.ld"], cwd=ROOT, check=True)
    kernel = "build/machine-check-target/x86_64-unknown-none/release/aunivra-kernel"
    subprocess.run([sys.executable, "scripts/pack-hybrid.py", "--loader", target + "aunivra-loader-bios",
                    "--kernel64", kernel, "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                    "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                    "--kernel-elf", kernel, "--omit-user", "--output", "build/aunivra-machine-check.img"], cwd=ROOT, check=True)


def run(mode):
    with checks.boot.Machine(mode, "aunivra-nmi-test.img", f"nmi-{mode}-{os.getpid()}",
                             checks.QEMU, checks.OVMF, memory_mb=128) as vm:
        vm.wait(lambda: "NMI_TEST_WAIT" in vm.serial())
        assert "HPET_READY" in vm.serial(), vm.serial()[-4000:]
        for _ in range(2):
            vm.qmp("inject-nmi")
            time.sleep(0.15)
        vm.wait(lambda: "NMI_TEST_PASS" in vm.serial())
        log = vm.serial()
        count = sum(int(line.split("count=")[1]) for line in log.splitlines() if "NMI_HANDLED count=" in line)
        assert count == 2 and "AUNIVRA: PANIC" not in log and "USER_FAULT" not in log, log[-4000:]
        print(f"PASS {mode}: HPET and {count} NMIs during userspace execution")

    with checks.boot.Machine(mode, "aunivra-machine-check.img", f"machine-check-{mode}-{os.getpid()}",
                             checks.QEMU, checks.OVMF, memory_mb=128) as vm:
        vm.wait(lambda: "MACHINE_CHECK" in vm.serial())
        log = vm.serial()
        assert "EXCEPTION vector=0x0000000000000012" in log, log[-4000:]
        assert "MACHINE_CHECK cap=" in log or "MACHINE_CHECK_MCA_UNAVAILABLE" in log, log[-4000:]
        print(f"PASS {mode}: simulated machine-check fatal path")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--no-build", action="store_true")
    if not parser.parse_args().no_build:
        build()
    for mode in ("max", "uefi"):
        run(mode)
