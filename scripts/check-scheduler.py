"""Build and exercise the x86-64 scheduler through real ring-3 programs."""
import argparse
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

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
    for binary in ("scheduler-test", "scheduler-peer", "scheduler-arguments", "scheduler-stress",
                   "scheduler-pressure", "scheduler-fault", "scheduler-persist"):
        subprocess.run(["cargo", "rustc", "--release", "-p", "aunivra-scheduler-test",
                        "--bin", binary, "--target", "x86_64-unknown-none", "--",
                        "-C", "relocation-model=static", "-C",
                        "link-arg=-Tcrates/scheduler-test/linker.ld"], cwd=ROOT, check=True)
    target = "target/x86_64-unknown-none/release/"
    common = [sys.executable, "scripts/pack-hybrid.py",
                    "--loader", target + "aunivra-loader-bios",
                    "--kernel64", target + "aunivra-kernel",
                    "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                    "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                    "--kernel-elf", target + "aunivra-kernel",
                    "--extra-file", "PEER.ELF=" + target + "scheduler-peer",
                    "--extra-file", "ARGS.ELF=" + target + "scheduler-arguments",
                    "--extra-file", "SHELL.ELF=" + target + "aunivra-user-shell",
                    "--extra-file", "FALL.ELF=" + target + "scheduler-fault",
                    "--extra-file", "PRESS.ELF=" + target + "scheduler-pressure"]
    for binary, image in (("scheduler-test", "test"), ("scheduler-stress", "stress")):
        subprocess.run([*common, "--user-elf", target + binary,
                        "--output", f"build/aunivra-scheduler-{image}.img"], cwd=ROOT, check=True)
    subprocess.run([*common, "--user-elf", target + "scheduler-persist", "--data-volume",
                    "--output", "build/aunivra-persist-test.img"], cwd=ROOT, check=True)


def exercise(mode, timeout, stress=False, cores=1):
    name = "stress" if stress else "test"
    marker = "STRESS_PASS" if stress else "SCHED_TEST_PASS"
    with boot.Machine(mode, f"aunivra-scheduler-{name}.img", f"scheduler-{name}-{mode}-{os.getpid()}",
                      QEMU, OVMF, memory_mb=128, cores=cores) as vm:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline and vm.process.poll() is None:
            log = vm.serial()
            if any(failure in log for failure in
                   ("SCHED_TEST_FAIL", "SCHED_TEST_PANIC", "STRESS_FAIL", "STRESS_PANIC",
                    "AUNIVRA: PANIC", "USER_MEMORY_LEAK", "SCHEDULER_DEADLOCK")):
                raise AssertionError(log[-5000:])
            if marker in log and "USER_MEMORY_RECLAIMED" in log:
                print(f"PASS {mode}: {name}" + (f" ({cores} virtual CPUs)" if cores > 1 else ""))
                for line in log.splitlines():
                    if "STRESS_METRICS" in line:
                        print(line)
                return
            if "USER_PROCESS_RETURNED" in log and marker not in log:
                raise AssertionError(f"{mode}: {name} exited early\n{log[-5000:]}")
            time.sleep(0.05)
        raise AssertionError(f"{mode}: timed out\n{vm.serial()[-5000:]}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--stress", action="store_true", help="also run 100 processes, 1000 threads and memory exhaustion")
    parser.add_argument("--cores", type=int, default=1, help="number of virtual CPUs exposed to QEMU")
    args = parser.parse_args()
    if args.cores < 1:
        parser.error("cores must be positive")
    if not args.no_build:
        build()
    for mode in ("max", "uefi"):
        exercise(mode, args.timeout, cores=args.cores)
        if args.stress:
            exercise(mode, args.timeout, stress=True, cores=args.cores)
