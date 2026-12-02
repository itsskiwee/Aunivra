"""Exercise the user-mode event ABI on BIOS and UEFI QEMU."""
import os
from pathlib import Path
import runpy
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
BUILD = ROOT / "build"
QEMU = r"C:\msys64\ucrt64\bin\qemu-system-x86_64.exe"
OVMF = os.environ.get("AUNIVRA_OVMF_CODE") or r"C:\msys64\ucrt64\share\qemu\edk2-x86_64-code.fd"
BOOT = runpy.run_path(str(ROOT / "scripts/check-boot.py"), run_name="aunivra_check_boot")
Machine = BOOT["Machine"]


def main():
    try:
        fixtures = (("key", "--poll-event-kind", "key", False),
                    ("pointer", "--poll-event-kind", "pointer", False),
                    ("empty", "--poll-status", "empty", False),
                    ("bad-pointer", "--poll-status", "bad-pointer", False),
                    ("no-device", "--poll-status", "no-device", True))
        for name, option, value, no_devices in fixtures:
            elf = BUILD / f"init-{name}-input.elf"
            subprocess.run([sys.executable, str(ROOT / "scripts/make-user-elf.py"),
                            "--output", str(elf), option, value], check=True, cwd=ROOT)
            subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                            str(ROOT / "scripts/build-hybrid.ps1"), "-UserElf", str(elf)],
                           check=True, cwd=ROOT)

            modes = ("max",) if no_devices else ("max", "uefi")
            for mode in modes:
                with Machine(mode, "aunivra-hybrid.img",
                             f"input-{name}-{mode}", QEMU, OVMF,
                             no_8042=no_devices) as vm:
                    vm.wait(lambda: "AUNIVRA: USER_PROCESS_ENTER" in vm.serial())
                    if name == "key":
                        vm.key("a")
                    elif name == "pointer":
                        vm.qmp("input-send-event", events=[
                            {"type": "rel", "data": {"axis": "x", "value": 7}},
                            {"type": "btn", "data": {"button": "left", "down": True}},
                        ])
                    suffix = (f"{name.upper()}_EVENT_OK" if name in ("key", "pointer")
                              else f"{name.upper().replace('-', '_')}_OK")
                    marker = f"AUNIVRA: USER_{suffix}"
                    vm.wait(lambda: f"AUNIVRA: USER_OUTPUT {marker}\n" in vm.serial())
                    vm.wait(lambda: "AUNIVRA: USER_MEMORY_RECLAIMED" in vm.serial())
                    assert "AUNIVRA: EXCEPTION" not in vm.serial()
                print(f"PASS user {name} input syscall {mode}", flush=True)
        elf = BUILD / "init-ctrl-c-input.elf"
        subprocess.run([sys.executable, str(ROOT / "scripts/make-user-elf.py"),
                        "--output", str(elf), "--poll-event-kind", "key",
                        "--poll-event-code", "0x2e"], check=True, cwd=ROOT)
        subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                        str(ROOT / "scripts/build-hybrid.ps1"), "-UserElf", str(elf)],
                       check=True, cwd=ROOT)
        for mode in ("max", "uefi"):
            with Machine(mode, "aunivra-hybrid.img", f"input-ctrl-c-{mode}", QEMU, OVMF) as vm:
                vm.wait(lambda: "AUNIVRA: USER_PROCESS_ENTER" in vm.serial())
                vm.key("ctrl-c")
                vm.wait(lambda: "AUNIVRA: USER_PROCESS_SIGINT" in vm.serial())
                vm.wait(lambda: "AUNIVRA: USER_PROCESS_RETURNED" in vm.serial())
                vm.wait(lambda: "AUNIVRA: USER_MEMORY_RECLAIMED" in vm.serial())
                assert "AUNIVRA: USER_FAULT" not in vm.serial()
            print(f"PASS user Ctrl+C recovery {mode}", flush=True)
    finally:
        subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                        str(ROOT / "scripts/build-hybrid.ps1")], check=True, cwd=ROOT)


if __name__ == "__main__":
    main()
