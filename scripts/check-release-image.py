"""Compare release images from two independent clean Cargo target trees."""
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
NIGHTLY = "nightly-2026-11-17-x86_64-pc-windows-gnu"


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def source_digest():
    paths = [ROOT / p for p in ("Cargo.toml", "Cargo.lock", "rust-toolchain",
             "scripts/pack-hybrid.py", "scripts/pack-bios.py", "scripts/pack-tiny.py",
             "scripts/make-user-elf.py", "LICENSE-MIT")]
    for name in ("crates", "targets"):
        paths.extend(p for p in (ROOT / name).rglob("*") if p.is_file() and "__pycache__" not in p.parts)
    h = hashlib.sha256()
    for p in sorted(paths):
        h.update(p.relative_to(ROOT).as_posix().encode())
        h.update(bytes.fromhex(digest(p)))
    return h.hexdigest()


def build(directory):
    target = directory / "target"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    env.pop("RUSTFLAGS", None)

    def run(args, flags=None):
        current = dict(env)
        if flags:
            current["RUSTFLAGS"] = flags
        subprocess.run(args, cwd=ROOT, env=current, check=True)

    for package, script in (("aunivra-kernel", "crates/kernel/linker.ld"),
                            ("aunivra-user-shell", "crates/user-shell/linker.ld"),
                            ("aunivra-net-tools", "crates/user-shell/linker.ld")):
        run(["cargo", "rustc", "--locked", "--release", "-p", package, "--target", "x86_64-unknown-none",
             "--", "-C", "relocation-model=static", "-C", f"link-arg=-T{script}"])
    run(["cargo", "build", "--locked", "--release", "-p", "aunivra-loader-uefi", "--target", "x86_64-unknown-uefi"])
    run(["cargo", "+" + NIGHTLY, "build", "--locked", "-Zjson-target-spec", "-Zbuild-std=core,compiler_builtins",
         "-Zbuild-std-features=compiler-builtins-mem", "--release", "-p", "aunivra-kernel", "--target",
         "targets/i686-aunivra.json"], "-C relocation-model=static -C link-arg=-Tcrates/kernel/linker32.ld")
    run(["cargo", "build", "--locked", "--release", "-p", "aunivra-loader-bios", "--target", "x86_64-unknown-none"],
        "-C relocation-model=static -C link-arg=-Tcrates/loader-bios/linker.ld")
    init = directory / "INIT.ELF"
    run([sys.executable, "scripts/make-user-elf.py", "--output", str(init)])
    x64 = target / "x86_64-unknown-none/release"
    image = directory / "hybrid.img"
    run([sys.executable, "scripts/pack-hybrid.py", "--loader", str(x64 / "aunivra-loader-bios"),
         "--kernel64", str(x64 / "aunivra-kernel"), "--kernel32", str(target / "i686-aunivra/release/aunivra-kernel"),
         "--uefi-loader", str(target / "x86_64-unknown-uefi/release/aunivra-loader-uefi.efi"),
         "--kernel-elf", str(x64 / "aunivra-kernel"), "--user-elf", str(init),
         "--extra-file", "SHELL.ELF=" + str(x64 / "aunivra-user-shell"),
         "--extra-file", "NET.ELF=" + str(x64 / "aunivra-net"), "--data-volume", "--output", str(image)])
    bios = directory / "bios.img"
    run([sys.executable, "scripts/pack-bios.py", "--loader", str(x64 / "aunivra-loader-bios"),
         "--kernel64", str(x64 / "aunivra-kernel"), "--kernel32", str(target / "i686-aunivra/release/aunivra-kernel"),
         "--output", str(bios)])
    tiny_flags = "-C relocation-model=static -C link-arg=-Tcrates/tiny-kernel/linker.ld"
    tiny_build = ["cargo", "+" + NIGHTLY, "build", "--locked", "-Zjson-target-spec", "-Zbuild-std=core,compiler_builtins",
                  "-Zbuild-std-features=compiler-builtins-mem", "--release", "--target", "targets/i686-aunivra.json"]
    run([*tiny_build, "-p", "aunivra-tiny-kernel"], tiny_flags)
    run(["cargo", "build", "--locked", "--release", "-p", "aunivra-tiny-loader", "--target", "x86_64-unknown-none"],
        "-C relocation-model=static -C link-arg=-Tcrates/tiny-loader/linker.ld")
    tiny_loader = x64 / "aunivra-tiny-loader"
    tiny_kernel = target / "i686-aunivra/release/aunivra-tiny-kernel"
    run([sys.executable, "scripts/pack-tiny.py", str(tiny_loader), str(tiny_kernel), str(directory / "tiny.img")])
    run([*tiny_build, "-p", "aunivra-tiny-kernel", "--features", "expanded"], tiny_flags)
    run([*tiny_build, "-p", "aunivra-tiny-abi", "--bins"],
        "-C relocation-model=static -C link-arg=-Tcrates/tiny-abi/user.ld -C link-arg=--nmagic")
    run([sys.executable, "scripts/pack-tiny.py", str(tiny_loader), str(tiny_kernel), str(directory / "expanded.img"),
         "--programs", str(target / "i686-aunivra/release")])
    return {p.name: digest(p) for p in (image, bios, directory / "tiny.img", directory / "tiny.rom",
                                      directory / "expanded.img", directory / "expanded.rom")}


if __name__ == "__main__":
    before = source_digest()
    with tempfile.TemporaryDirectory(prefix="aunivra-image-repro-") as tmp:
        first, second = Path(tmp) / "first", Path(tmp) / "second"
        first.mkdir()
        second.mkdir()
        a, b = build(first), build(second)
    if source_digest() != before:
        raise SystemExit("Sources changed during the builds")
    for name in a:
        print(f"{name} {a[name]} {b[name]}")
    if a != b:
        raise SystemExit("Release images differ")
    print("PASS reproducible complete release images")
