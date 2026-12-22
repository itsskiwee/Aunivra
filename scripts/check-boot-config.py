"""Exercise normal, recovery and invalid boot configurations under QEMU."""
import argparse
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("check_boot", ROOT / "scripts/check-boot.py")
boot = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = boot
spec.loader.exec_module(boot)
QEMU = shutil.which("qemu-system-x86_64") or r"C:\msys64\ucrt64\bin\qemu-system-x86_64.exe"
OVMF = os.environ.get("AUNIVRA_OVMF_CODE") or r"C:\msys64\ucrt64\share\qemu\edk2-x86_64-code.fd"
TARGET = "target/x86_64-unknown-none/release/"


def pack(config, directory, name):
    source = directory / f"{name}.cfg"
    source.write_bytes(config)
    image = directory / f"{name}.img"
    subprocess.run([sys.executable, "scripts/pack-hybrid.py",
                    "--loader", TARGET + "aunivra-loader-bios",
                    "--kernel64", TARGET + "aunivra-kernel",
                    "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                    "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                    "--kernel-elf", TARGET + "aunivra-kernel", "--user-elf", "build/INIT.ELF",
                    "--extra-file", "BOOT.CFG=" + str(source),
                    "--extra-file", "SHELL.ELF=" + TARGET + "aunivra-user-shell",
                    "--output", str(image)], cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
    return image


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--no-build", action="store_true")
    args = parser.parse_args()
    if not args.no_build:
        subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                        "scripts/build-hybrid.ps1"], cwd=ROOT, check=True)
    cases = (
        ("custom", b"mode=normal\ninit=/AUNIVRA/SHELL.ELF\n", "Aunivra user shell", False),
        ("recovery", b"mode=recovery\n", "KERNEL_SHELL_READY", True),
        ("invalid", b"init=/AUNIVRA/../BAD.ELF\n", "BOOT_CONFIG_INVALID", True),
        ("missing", b"init=/AUNIVRA/MISSING.ELF\n", "USER_FILE_UNAVAILABLE", True),
    )
    with tempfile.TemporaryDirectory(prefix="boot-config-", dir=ROOT / "build") as temp:
        for name, config, marker, recovery in cases:
            image = pack(config, Path(temp), name)
            for mode in ("max", "uefi"):
                with boot.Machine(mode, str(image), f"boot-config-{name}-{mode}", QEMU, OVMF, memory_mb=128) as vm:
                    vm.wait(lambda: marker in vm.serial())
                    if recovery:
                        vm.wait(lambda: "KERNEL_SHELL_READY" in vm.serial())
                        assert "BOOT_RECOVERY" in vm.serial() and "USER_PROCESS_ENTER" not in vm.serial()
                    else:
                        assert "USER_PROCESS_ENTER" in vm.serial() and "BOOT_RECOVERY" not in vm.serial()
                print(f"PASS {mode}: {name}")


if __name__ == "__main__":
    main()
