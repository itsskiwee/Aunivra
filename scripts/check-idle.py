"""Verify HPET one-shot and interrupt-only idle, plus the PIT fallback."""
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
    subprocess.run(["cargo", "rustc", "--release", "-p", "aunivra-scheduler-test", "--bin", "idle",
                    "--target", "x86_64-unknown-none", "--", "-C", "relocation-model=static",
                    "-C", "link-arg=-Tcrates/scheduler-test/linker.ld"], cwd=ROOT, check=True)
    target = "target/x86_64-unknown-none/release/"
    subprocess.run([sys.executable, "scripts/pack-hybrid.py", "--loader", target + "aunivra-loader-bios",
                    "--kernel64", target + "aunivra-kernel", "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                    "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                    "--kernel-elf", target + "aunivra-kernel", "--user-elf", target + "idle",
                    "--output", "build/aunivra-idle-test.img"], cwd=ROOT, check=True)


def run(mode, no_acpi=False):
    with checks.boot.Machine(mode, "aunivra-idle-test.img", f"idle-{mode}-{no_acpi}-{os.getpid()}",
                             checks.QEMU, checks.OVMF, memory_mb=128, no_acpi=no_acpi) as vm:
        vm.wait(lambda: "IDLE_INPUT_WAIT" in vm.serial())
        time.sleep(0.15)
        vm.key("a")
        vm.wait(lambda: "IDLE_TEST_PASS" in vm.serial() and "USER_MEMORY_RECLAIMED" in vm.serial())
        log = vm.serial()
        if no_acpi:
            assert "TICKLESS_IDLE_" not in log, log[-4000:]
        else:
            assert all(m in log for m in ("TICKLESS_IDLE_DEADLINE", "TICKLESS_IDLE_INTERRUPT")), log[-4000:]
        assert "AUNIVRA: PANIC" not in log and "USER_FAULT" not in log, log[-4000:]
        print(f"PASS {mode}: {'PIT fallback' if no_acpi else 'HPET idle'}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--no-build", action="store_true")
    if not parser.parse_args().no_build:
        build()
    for mode in ("max", "uefi"):
        run(mode)
    run("max", no_acpi=True)
