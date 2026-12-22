"""Boot a kernel with optional NVMe and VirtIO drivers excluded."""
import argparse
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("scheduler_checks", ROOT / "scripts/check-scheduler.py")
checks = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = checks
spec.loader.exec_module(checks)
TARGET = "target/x86_64-unknown-none/release/"


def kernel(minimal):
    args = ["cargo", "rustc", "--release", "-p", "aunivra-kernel", "--target", "x86_64-unknown-none"]
    if minimal:
        args += ["--no-default-features"]
    subprocess.run([*args, "--", "-C", "relocation-model=static", "-C",
                    "link-arg=-Tcrates/kernel/linker.ld"], cwd=ROOT, check=True)


def build():
    checks.build()
    try:
        kernel(True)
        subprocess.run([sys.executable, "scripts/pack-hybrid.py", "--loader", TARGET + "aunivra-loader-bios",
                        "--kernel64", TARGET + "aunivra-kernel", "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                        "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                        "--kernel-elf", TARGET + "aunivra-kernel", "--user-elf", TARGET + "scheduler-test",
                        "--extra-file", "PEER.ELF=" + TARGET + "scheduler-peer",
                        "--extra-file", "ARGS.ELF=" + TARGET + "scheduler-arguments",
                        "--extra-file", "SHELL.ELF=" + TARGET + "aunivra-user-shell",
                        "--extra-file", "FALL.ELF=" + TARGET + "scheduler-fault",
                        "--extra-file", "PRESS.ELF=" + TARGET + "scheduler-pressure",
                        "--output", "build/aunivra-minimal-test.img"], cwd=ROOT, check=True)
    finally:
        kernel(False)


def run(mode, disk):
    # Keep the boot disk accessible through ATA/AHCI while presenting the
    # excluded storage controller as a separate device.
    with tempfile.TemporaryDirectory(dir=checks.BUILD) as directory:
        image = Path(directory) / "aux.img"
        with image.open("wb") as output:
            output.truncate(4 << 20)
        device = ("virtio-blk-pci,drive=aux,disable-modern=on" if disk == "virtio"
                  else "nvme,drive=aux,serial=AUNIVRA_TEST")
        extra = ["-drive", f"if=none,id=aux,format=raw,file={image}", "-device", device]
        with checks.boot.Machine(mode, "aunivra-minimal-test.img", f"minimal-{mode}-{disk}-{os.getpid()}",
                                 checks.QEMU, checks.OVMF, memory_mb=128, network=True,
                                 extra_devices=extra) as vm:
            vm.wait(lambda: "SCHED_TEST_PASS" in vm.serial() and "USER_MEMORY_RECLAIMED" in vm.serial())
            log = vm.serial()
            assert all(marker not in log for marker in
                       ("VIRTIO_NET_READY", "STORAGE_VIRTIO_BLK_READY", "STORAGE_NVME_READY",
                        "SCHED_TEST_FAIL", "AUNIVRA: PANIC")), log[-4000:]
            assert "vendor=1af4 device=1000" in log, log[-4000:]
            print(f"PASS {mode}: optional drivers excluded with {disk} and network devices present")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--no-build", action="store_true")
    if not parser.parse_args().no_build:
        build()
    for mode in ("max", "uefi"):
        for disk in ("virtio", "nvme"):
            run(mode, disk)
