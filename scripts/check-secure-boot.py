"""Exercise a signed UEFI chain with temporary test keys in QEMU."""
import argparse
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
QEMU_SHARE = Path("C:/msys64/ucrt64/share/qemu")


def run(args, env):
    result = subprocess.run([str(a) for a in args], cwd=ROOT, env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if result.returncode:
        raise RuntimeError(f"{Path(str(args[0])).name} failed\n{result.stdout[-4000:]}")


def build_fixtures():
    spec = importlib.util.spec_from_file_location("verified_checks", ROOT / "scripts/check-verified-boot.py")
    checks = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = checks
    spec.loader.exec_module(checks)
    checks.build()


def pack(work, name, loader, kernel, init, env):
    fixtures = ROOT / "build/verified-boot-check"
    run([sys.executable, "scripts/pack-hybrid.py",
         "--loader", fixtures / "bios", "--kernel64", fixtures / "kernel-dev",
         "--kernel32", fixtures / "kernel32", "--uefi-loader", loader,
         "--kernel-elf", kernel, "--user-elf", init,
         "--extra-file", f"SHELL.ELF={fixtures / 'peer'}",
         "--extra-file", f"BAD.ELF={fixtures / 'peer-tampered'}",
         "--extra-file", f"NET.ELF={fixtures / 'net'}", "--uefi-only",
         "--output", work / (name + ".img")], env)


def boot(args, work, name, expected, forbidden, env):
    variables = work / (name + "-vars.fd")
    shutil.copyfile(work / "enrolled.fd", variables)
    serial = work / (name + ".log")
    errors = work / (name + ".err")
    command = [args.qemu, "-accel", "tcg", "-machine", "q35,smm=on", "-m", "128",
               "-global", "driver=cfi.pflash01,property=secure,value=on",
               "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={args.secure_code}",
               "-drive", f"if=pflash,format=raw,unit=1,file={variables}",
               "-drive", f"format=raw,file={work / (name + '.img')},snapshot=on",
               "-boot", "order=c,strict=on", "-display", "none", "-monitor", "none",
               "-serial", f"file:{serial}", "-no-reboot"]
    with errors.open("w", encoding="utf-8") as output:
        process = subprocess.Popen(command, cwd=ROOT, env=env, stdout=output, stderr=output)
        try:
            deadline = time.monotonic() + 35
            log = ""
            while time.monotonic() < deadline and process.poll() is None:
                if serial.exists():
                    log = serial.read_text(errors="replace")
                if all(word in log for word in expected) or any(word in log for word in forbidden):
                    break
                time.sleep(0.1)
            if not all(word in log for word in expected) or any(word in log for word in forbidden):
                raise AssertionError(f"{name} failed\n{log[-4000:]}\n{errors.read_text(errors='replace')}")
        finally:
            if process.poll() is None:
                process.terminate()
            process.wait(timeout=10)
    print("PASS", name, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--qemu", default=shutil.which("qemu-system-x86_64") or
                        "C:/msys64/ucrt64/bin/qemu-system-x86_64.exe")
    parser.add_argument("--secure-code", type=Path, default=QEMU_SHARE / "edk2-x86_64-secure-code.fd")
    parser.add_argument("--vars-template", type=Path, default=QEMU_SHARE / "edk2-i386-vars.fd")
    for tool in ("openssl", "osslsigncode", "virt-fw-vars"):
        parser.add_argument("--" + tool, default=shutil.which(tool), help=f"path to {tool}")
    parser.add_argument("--skip-build", action="store_true", help="reuse check-verified-boot fixtures")
    args = parser.parse_args()
    for tool in ("openssl", "osslsigncode", "virt_fw_vars"):
        if not getattr(args, tool):
            parser.error(f"provide --{tool.replace('_', '-')}")
    for path in (args.secure_code, args.vars_template):
        if not path.is_file():
            parser.error(f"firmware file not found: {path}")
    if not args.skip_build:
        build_fixtures()
    fixtures = ROOT / "build/verified-boot-check"
    env = dict(os.environ)
    env["PATH"] = str(Path(args.qemu).resolve().parent) + os.pathsep + env.get("PATH", "")
    with tempfile.TemporaryDirectory(prefix="secure-chain-", dir=ROOT / "build") as temporary:
        work = Path(temporary)
        key, cert = work / "test.key", work / "test.crt"
        run([args.openssl, "req", "-x509", "-newkey", "rsa:2048", "-nodes",
             "-keyout", key, "-out", cert, "-days", "2", "-subj", "/CN=Aunivra QEMU Test/",
             "-addext", "extendedKeyUsage=codeSigning"], env)
        signed = work / "loader.efi"
        run([args.osslsigncode, "sign", "-certs", cert, "-key", key, "-h", "sha256",
             "-in", fixtures / "loader-verified", "-out", signed], env)
        run([args.osslsigncode, "verify", "-CAfile", cert, "-in", signed], env)
        guid = "81b6a175-5be6-4de8-a97a-12a4bdf74680"
        run([args.virt_fw_vars, "-i", args.vars_template, "--set-pk", guid, cert,
             "--add-kek", guid, cert, "--add-db", guid, cert, "--sb", "-o", work / "enrolled.fd"], env)
        kernel = fixtures / "kernel-verified"
        changed = bytearray(kernel.read_bytes())
        changed[-1] ^= 1
        tampered = work / "kernel-tampered"
        tampered.write_bytes(changed)
        for name, loader, image, init in (
            ("valid", signed, kernel, fixtures / "init"),
            ("altered-kernel", signed, tampered, fixtures / "init"),
            ("altered-init", signed, kernel, fixtures / "init-tampered"),
            ("unsigned-loader", fixtures / "loader-verified", kernel, fixtures / "init"),
        ):
            pack(work, name, loader, image, init, env)
        boot(args, work, "valid", ["KERNEL_AUTHENTICATED", "VERIFIED_PROGRAMS_PASS", "VERIFIED_SESSION_ENDED"],
             ["KERNEL_AUTHENTICATION_FAILED", "INIT_AUTHENTICATION_FAILED", "AUNIVRA: PANIC"], env)
        boot(args, work, "altered-kernel", ["KERNEL_AUTHENTICATION_FAILED"],
             ["KERNEL_ENTRY"], env)
        boot(args, work, "altered-init", ["INIT_AUTHENTICATION_FAILED"],
             ["USER_PROCESS_ENTER", "AUNIVRA: PANIC"], env)
        boot(args, work, "unsigned-loader", ["Access Denied"], ["AUNIVRA: LOADER_START"], env)


if __name__ == "__main__":
    main()
