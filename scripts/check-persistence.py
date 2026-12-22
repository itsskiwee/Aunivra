"""Verify persistent data and recovery using disposable QEMU disk images."""
import argparse
import importlib.util
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BUILD = ROOT / "build"
QEMU = shutil.which("qemu-system-x86_64") or r"C:\msys64\ucrt64\bin\qemu-system-x86_64.exe"
OVMF = os.environ.get("AUNIVRA_OVMF_CODE") or r"C:\msys64\ucrt64\share\qemu\edk2-x86_64-code.fd"
spec = importlib.util.spec_from_file_location("check_boot", ROOT / "scripts/check-boot.py")
boot = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = boot
spec.loader.exec_module(boot)


def build():
    subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                    "scripts/build-hybrid.ps1"], cwd=ROOT, check=True)
    subprocess.run(["cargo", "rustc", "--release", "-p", "aunivra-scheduler-test",
                    "--bin", "scheduler-persist", "--target", "x86_64-unknown-none", "--",
                    "-C", "relocation-model=static", "-C",
                    "link-arg=-Tcrates/scheduler-test/linker.ld"], cwd=ROOT, check=True)
    target = "target/x86_64-unknown-none/release/"
    subprocess.run([sys.executable, "scripts/pack-hybrid.py",
                    "--loader", target + "aunivra-loader-bios",
                    "--kernel64", target + "aunivra-kernel",
                    "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                    "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                    "--kernel-elf", target + "aunivra-kernel",
                    "--user-elf", target + "scheduler-persist", "--data-volume",
                    "--output", "build/aunivra-persist-test.img"], cwd=ROOT, check=True)


def run(mode, image, marker, step):
    with boot.Machine(mode, str(image), f"persist-{mode}-{step}-{os.getpid()}",
                      QEMU, OVMF, memory_mb=128, snapshot=False) as vm:
        vm.wait(lambda: marker in vm.serial() or "PERSIST_FAIL" in vm.serial())
        log = vm.serial()
        assert marker in log and "PERSIST_FAIL" not in log, log[-4000:]
        assert "DATA_VOLUME_MOUNTED" in log, log[-4000:]
        assert "AUNIVRA: PANIC" not in log and "USER_MEMORY_LEAK" not in log, log[-4000:]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--no-build", action="store_true")
    if not parser.parse_args().no_build:
        build()
    with tempfile.TemporaryDirectory(prefix="aunivra-persist-") as tmp:
        for mode in ("max", "uefi"):
            image = Path(tmp) / f"{mode}.img"
            shutil.copyfile(BUILD / "aunivra-persist-test.img", image)
            run(mode, image, "PERSIST_WRITTEN", "write")
            run(mode, image, "PERSIST_RESTORED", "read")
            # The second commit uses slot zero. Damage its payload to force
            # recovery from the previous, independently checksummed slot.
            with image.open("r+b") as disk:
                mbr = disk.read(512)
                start = struct.unpack_from("<I", mbr, 462 + 8)[0]
                disk.seek((start + 1) * 512)
                byte = disk.read(1)
                disk.seek((start + 1) * 512)
                disk.write(bytes([byte[0] ^ 0xff]))
            run(mode, image, "PERSIST_RECOVERED", "recover")
            print(f"PASS persistent write, restart and recovery {mode}")


if __name__ == "__main__":
    main()
