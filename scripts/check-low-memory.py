"""Exercise repeated memory exhaustion and recovery with small QEMU guests."""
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
    for binary in ("scheduler-low-memory", "scheduler-pressure"):
        subprocess.run(["cargo", "rustc", "--release", "-p", "aunivra-scheduler-test", "--bin", binary,
                        "--target", "x86_64-unknown-none", "--", "-C", "relocation-model=static",
                        "-C", "link-arg=-Tcrates/scheduler-test/linker.ld"], cwd=ROOT, check=True)
    target = "target/x86_64-unknown-none/release/"
    subprocess.run([sys.executable, "scripts/pack-hybrid.py", "--loader", target + "aunivra-loader-bios",
                    "--kernel64", target + "aunivra-kernel", "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                    "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                    "--kernel-elf", target + "aunivra-kernel", "--user-elf", target + "scheduler-low-memory",
                    "--extra-file", "PRESS.ELF=" + target + "scheduler-pressure",
                    "--output", "build/aunivra-low-memory.img"], cwd=ROOT, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--no-build", action="store_true")
    if not parser.parse_args().no_build:
        build()
    for mode, memory in (("max", 32), ("max", 64), ("uefi", 64), ("uefi", 128)):
        with checks.boot.Machine(mode, "aunivra-low-memory.img", f"low-memory-{mode}-{memory}-{os.getpid()}",
                                 checks.QEMU, checks.OVMF, memory_mb=memory) as vm:
            deadline = time.monotonic() + 180
            while time.monotonic() < deadline and vm.process.poll() is None:
                log = vm.serial()
                if any(marker in log for marker in ("LOW_MEMORY_PASS", "LOW_MEMORY_FAIL", "AUNIVRA: PANIC")):
                    break
                time.sleep(0.05)
            log = vm.serial()
            assert "LOW_MEMORY_PASS" in log and "LOW_MEMORY_FAIL" not in log and "AUNIVRA: PANIC" not in log, log[-4000:]
            print(f"PASS {mode}: {memory} MiB memory pressure")
