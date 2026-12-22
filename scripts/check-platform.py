"""Build and verify boot, input, graphics, shell and low-memory profiles."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def run(args):
    print("Running", " ".join(args), flush=True)
    subprocess.run(args, cwd=ROOT, check=True)


def powershell(script, *args):
    run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "scripts/" + script, *args])


def check(name, *args):
    run([sys.executable, "scripts/" + name, *args])


if __name__ == "__main__":
    try:
        powershell("build-hybrid.ps1")
        for flag in ("-TestException", "-TestExceptionError", "-TestDoubleFault", "-TestUnexpectedIrq",
                     "-TestInput", "-TestGraphics"):
            powershell("build-hybrid.ps1", flag)
        for case in ("exact", "overflow"):
            powershell("build-bios.ps1", "-TestE820", case)
        # The E820 fixtures replace the shared loader artifact. Restore the
        # ordinary loader before later checks construct their own images.
        powershell("build-hybrid.ps1")
        check("check-boot.py")
        check("check-graphics.py")
        check("check-shell.py")
        check("check-input-syscall.py")
        powershell("build-tiny.ps1")
        powershell("build-tiny.ps1", "-Expanded")
        check("check-tiny.py")
        check("check-apps.py", "--cycles", "5")
    finally:
        powershell("build-hybrid.ps1")
