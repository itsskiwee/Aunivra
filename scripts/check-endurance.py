"""Run repeated scheduling and memory stress in one guest for a wall-clock duration."""
import argparse
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("scheduler_checks", ROOT / "scripts/check-scheduler.py")
checks = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = checks
spec.loader.exec_module(checks)


def build():
    checks.build()
    target = "target/x86_64-unknown-none/release/"
    subprocess.run(["cargo", "rustc", "--release", "-p", "aunivra-scheduler-test", "--bin",
                    "scheduler-endurance", "--target", "x86_64-unknown-none", "--",
                    "-C", "relocation-model=static", "-C", "link-arg=-Tcrates/scheduler-test/linker.ld"],
                   cwd=ROOT, check=True)
    subprocess.run([sys.executable, "scripts/pack-hybrid.py", "--loader", target + "aunivra-loader-bios",
                    "--kernel64", target + "aunivra-kernel", "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                    "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                    "--kernel-elf", target + "aunivra-kernel", "--user-elf", target + "scheduler-endurance",
                    "--extra-file", "PEER.ELF=" + target + "scheduler-peer",
                    "--extra-file", "FALL.ELF=" + target + "scheduler-fault",
                    "--extra-file", "PRESS.ELF=" + target + "scheduler-pressure",
                    "--output", "build/aunivra-endurance.img"], cwd=ROOT, check=True)


def run(mode, seconds):
    # Each run owns its image so a subsequent build cannot alter a running guest.
    image = checks.BUILD / f"endurance-run-{mode}-{os.getpid()}.img"
    shutil.copyfile(checks.BUILD / "aunivra-endurance.img", image)
    try:
        with checks.boot.Machine(mode, image.name, f"endurance-{mode}-{os.getpid()}",
                                 checks.QEMU, checks.OVMF, memory_mb=128) as vm:
            start = None
            stop_sent = False
            last_report = None
            deadline = time.monotonic() + 120
            offset = cycles = 0
            carry = tail = b""
            while time.monotonic() < deadline and vm.process.poll() is None:
                if vm.log.exists():
                    with vm.log.open("rb") as serial:
                        serial.seek(offset)
                        data = serial.read()
                        offset = serial.tell()
                    block = carry + data
                    # Count markers crossing a read boundary exactly once.
                    marker = b"ENDURANCE_CYCLE"
                    position = 0
                    while (position := block.find(marker, position)) != -1:
                        if position + len(marker) > len(carry):
                            cycles += 1
                        position += len(marker)
                    if start is None and b"ENDURANCE_START" in block:
                        start = time.monotonic()
                        deadline = start + seconds + max(300, seconds // 4)
                    now = time.monotonic()
                    if start is not None and (last_report is None or now - last_report >= 60):
                        print(f"{mode}: {cycles} cycles, {int(now - start)}s elapsed", flush=True)
                        last_report = now
                    if start is not None and not stop_sent and now - start >= seconds:
                        vm.key("f12")
                        stop_sent = True
                    tail = (tail + data)[-5000:]
                    carry = block[-128:]
                    if any(failure in block for failure in
                           (b"STRESS_FAIL", b"STRESS_PANIC", b"USER_MEMORY_LEAK",
                            b"SCHEDULER_DEADLOCK", b"AUNIVRA: PANIC")):
                        raise AssertionError(tail.decode(errors="replace"))
                    passed = tail.find(b"ENDURANCE_PASS")
                    returned = tail.find(b"USER_PROCESS_RETURNED", passed) if passed >= 0 else -1
                    reclaimed = tail.find(b"USER_MEMORY_RECLAIMED", returned) if returned >= 0 else -1
                    if reclaimed >= 0:
                        if start is None or not stop_sent:
                            raise AssertionError("Guest stopped before the host requested it")
                        elapsed = time.monotonic() - start
                        if elapsed < seconds:
                            raise AssertionError(f"Guest finished after {elapsed:.1f}s of host time, expected {seconds}s")
                        print(f"PASS {mode}: {cycles} cycles in {elapsed:.1f}s", flush=True)
                        return
                    if b"USER_PROCESS_RETURNED" in tail and passed < 0:
                        raise AssertionError(tail.decode(errors="replace"))
                time.sleep(1)
            raise AssertionError(tail.decode(errors="replace") or "QEMU exited")
    finally:
        image.unlink(missing_ok=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--seconds", type=int, default=86400, help="wall-clock duration per guest")
    parser.add_argument("--mode", choices=("max", "uefi", "both"), default="max")
    parser.add_argument("--no-build", action="store_true", help="use the already built endurance image")
    args = parser.parse_args()
    if args.seconds < 1: parser.error("seconds must be positive")
    if not args.no_build: build()
    for mode in (("max", "uefi") if args.mode == "both" else (args.mode,)):
        run(mode, args.seconds)
