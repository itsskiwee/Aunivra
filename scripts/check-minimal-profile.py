"""Boot the distributable minimal profile with optional devices present."""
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
                        "scripts/build-minimal.ps1"], cwd=ROOT, check=True)
    for mode in ("max", "uefi"):
        with checks.boot.Machine(mode, "aunivra-minimal.img", f"minimal-profile-{mode}-{os.getpid()}",
                                 checks.QEMU, checks.OVMF, memory_mb=128, network=True) as vm:
            vm.wait(lambda: "USER_PROCESS_RETURNED" in vm.serial())
            log = vm.serial()
            assert "USER_HELLO" in log and "vendor=1af4 device=1000" in log, log[-4000:]
            assert not any(marker in log for marker in ("VIRTIO_NET_READY", "STORAGE_VIRTIO_BLK_READY",
                                                        "STORAGE_NVME_READY", "AUNIVRA: PANIC")), log[-4000:]
            print(f"PASS {mode}: minimal profile")
