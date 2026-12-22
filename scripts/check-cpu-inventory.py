"""Verify ACPI processor discovery while the kernel runs on the boot CPU."""
import argparse
import importlib.util
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("scheduler_checks", ROOT / "scripts/check-scheduler.py")
checks = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = checks
spec.loader.exec_module(checks)

if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--no-build", action="store_true")
    if not parser.parse_args().no_build:
        subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                        "scripts/build-hybrid.ps1"], cwd=ROOT, check=True)
    for mode in ("max", "uefi"):
        for processors in (1, 4):
            with checks.boot.Machine(mode, "aunivra-hybrid.img", f"cpu-inventory-{mode}-{processors}-{os.getpid()}",
                                     checks.QEMU, checks.OVMF, memory_mb=128, cores=processors) as vm:
                marker = f"CPU_INVENTORY enabled_processors={processors} active_processors=1 truncated=0"
                vm.wait(lambda: marker in vm.serial())
                assert "AUNIVRA: PANIC" not in vm.serial(), vm.serial()[-4000:]
            print(f"PASS {mode}: {processors} advertised processors")
