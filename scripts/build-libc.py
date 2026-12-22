"""Build the freestanding x86-64 C library and its test program."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "build" / "libc"


def build(clang=None):
    clang = clang or os.environ.get("AUNIVRA_CLANG") or shutil.which("clang")
    local = ROOT / "build/clang-toolchain/ucrt64/bin/clang.exe"
    if not clang and local.exists():
        clang = str(local)
    if not clang:
        raise RuntimeError("Install Clang or set AUNIVRA_CLANG to its executable")
    ar = shutil.which("llvm-ar") or shutil.which("ar")
    if not ar:
        raise RuntimeError("An archive tool such as llvm-ar or ar is required")
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    host = next(line.split(": ", 1)[1] for line in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if line.startswith("host: "))
    linker = sysroot / "lib/rustlib" / host / "bin" / ("rust-lld.exe" if os.name == "nt" else "rust-lld")
    OUT.mkdir(parents=True, exist_ok=True)
    flags = ["-target", "x86_64-unknown-none-elf", "-O2", "-ffreestanding", "-fno-builtin",
             "-fno-pic", "-mno-red-zone", "-fno-unwind-tables",
             "-fno-asynchronous-unwind-tables", "-Wall", "-Wextra", "-Werror",
             "-nostdinc", "-I", str(ROOT / "crates/libc/include")]
    for source, name, protection in (
        ("src/crt0.c", "crt0", ["-fno-stack-protector"]),
        ("src/stack_guard.c", "stack_guard", ["-fno-stack-protector"]),
        ("src/libc.c", "libc", ["-fstack-protector-strong", "-mstack-protector-guard=global"]),
        ("examples/demo.c", "demo", ["-fstack-protector-strong", "-mstack-protector-guard=global"]),
    ):
        subprocess.run([clang, *flags, *protection, "-c", str(ROOT / "crates/libc" / source),
                        "-o", str(OUT / f"{name}.o")], check=True)
    subprocess.run([ar, "rcs", str(OUT / "libc.a"), str(OUT / "libc.o"),
                    str(OUT / "stack_guard.o")], check=True)
    subprocess.run([str(linker), "-flavor", "gnu", "-T", str(ROOT / "crates/scheduler-test/linker.ld"),
                    "-o", str(OUT / "demo.elf"), str(OUT / "crt0.o"), str(OUT / "demo.o"),
                    str(OUT / "libc.a")], check=True)
    return OUT / "demo.elf"


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--clang")
    print(build(parser.parse_args().clang))
