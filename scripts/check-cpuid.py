"""Verify the kernel's on-demand CPUID report on BIOS and UEFI."""
import argparse
import importlib.util
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("check_boot", ROOT / "scripts/check-boot.py")
boot = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = boot
spec.loader.exec_module(boot)
QEMU = shutil.which("qemu-system-x86_64") or r"C:\msys64\ucrt64\bin\qemu-system-x86_64.exe"
OVMF = os.environ.get("AUNIVRA_OVMF_CODE") or r"C:\msys64\ucrt64\share\qemu\edk2-x86_64-code.fd"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--no-build", action="store_true")
    args = parser.parse_args()
    if not args.no_build:
        subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                        "scripts/build-hybrid.ps1"], cwd=ROOT, check=True)
    for mode in ("max", "qemu64", "uefi"):
        with boot.Machine(mode, "aunivra-hybrid.img", f"cpuid-{mode}", QEMU, OVMF, memory_mb=128) as vm:
            vm.wait(lambda: "USER_PROCESS_RETURNED" in vm.serial())
            for key in ("c", "p", "u", "ret"):
                vm.key(key)
            vm.wait(lambda: "CPUID_DUMP_END" in vm.serial())
            log = vm.serial().split("CPUID_DUMP_BEGIN", 1)[1].split("CPUID_DUMP_END", 1)[0]
            rows = re.findall(r"CPUID leaf=([0-9a-f]{8}) sub=([0-9a-f]+) eax=([0-9a-f]{8})", log)
            leaves = {(int(leaf, 16), int(sub, 16)): int(eax, 16) for leaf, sub, eax in rows}
            assert (0, 0) in leaves and (1, 0) in leaves and (0x80000000, 0) in leaves, log
            assert all((leaf, 0) in leaves for leaf in range(leaves[0, 0] + 1)), log
            assert "TRUNCATED" not in log, log
            if leaves[0, 0] >= 7:
                assert all((7, sub) in leaves for sub in range(leaves[7, 0] + 1)), log
            print(f"PASS {mode}: {len(rows)} CPUID records")


if __name__ == "__main__":
    main()
