"""Verify legacy VirtIO block access and recovery on a disposable QEMU disk."""
import argparse
import importlib.util
import os
from pathlib import Path
import shutil
import struct
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("persistence", ROOT / "scripts/check-persistence.py")
persistence = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = persistence
spec.loader.exec_module(persistence)


def run(image, marker, step):
    with persistence.boot.Machine(
        "uefi", str(image), f"virtio-{step}-{os.getpid()}",
        persistence.QEMU, persistence.OVMF, memory_mb=128, snapshot=False, virtio=True
    ) as vm:
        vm.wait(lambda: marker in vm.serial() or "PERSIST_FAIL" in vm.serial())
        log = vm.serial()
        assert marker in log and "STORAGE_VIRTIO_BLK_READY" in log, log[-5000:]
        assert "DATA_VOLUME_MOUNTED" in log and "AUNIVRA: PANIC" not in log, log[-5000:]
        assert "USER_MEMORY_LEAK" not in log, log[-5000:]


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--no-build", action="store_true")
    if not parser.parse_args().no_build:
        persistence.build()
    with tempfile.TemporaryDirectory(prefix="aunivra-virtio-") as tmp:
        image = Path(tmp) / "virtio.img"
        shutil.copyfile(ROOT / "build/aunivra-persist-test.img", image)
        run(image, "PERSIST_WRITTEN", "write")
        run(image, "PERSIST_RESTORED", "read")
        with image.open("r+b") as disk:
            mbr = disk.read(512)
            start = struct.unpack_from("<I", mbr, 462 + 8)[0]
            disk.seek((start + 1) * 512)
            byte = disk.read(1)
            disk.seek((start + 1) * 512)
            disk.write(bytes([byte[0] ^ 0xff]))
        run(image, "PERSIST_RECOVERED", "recover")
    print("PASS VirtIO block UEFI write, restart and recovery")
