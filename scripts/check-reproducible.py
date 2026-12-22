"""Build the x86-64 kernel and UEFI loader twice and compare their bytes."""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def source_digest():
    files = [ROOT / "Cargo.toml", ROOT / "Cargo.lock"]
    for name in ("kernel", "boot-protocol", "x86-io", "loader-uefi"):
        files.extend(p for p in (ROOT / "crates" / name).rglob("*") if p.is_file())
    h = hashlib.sha256()
    for path in sorted(files):
        h.update(path.relative_to(ROOT).as_posix().encode())
        h.update(bytes.fromhex(digest(path)))
    return h.hexdigest()


def build(target):
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    commands = [
        ["cargo", "rustc", "--release", "-p", "aunivra-kernel",
         "--target", "x86_64-unknown-none", "--", "-C", "relocation-model=static",
         "-C", "link-arg=-Tcrates/kernel/linker.ld"],
        ["cargo", "build", "--release", "-p", "aunivra-loader-uefi",
         "--target", "x86_64-unknown-uefi"],
    ]
    for command in commands:
        subprocess.run(command, cwd=ROOT, env=env, check=True)
    return {
        "kernel": digest(target / "x86_64-unknown-none/release/aunivra-kernel"),
        "uefi": digest(target / "x86_64-unknown-uefi/release/aunivra-loader-uefi.efi"),
    }


if __name__ == "__main__":
    before = source_digest()
    with tempfile.TemporaryDirectory(prefix="aunivra-repro-") as temp:
        first = build(Path(temp) / "first")
        second = build(Path(temp) / "second")
        if source_digest() != before:
            raise SystemExit("Sources changed during the builds")
        for name, checksum in first.items():
            print(f"{name} {checksum}")
            if second[name] != checksum:
                raise SystemExit(f"{name} differs: {second[name]}")
    print("PASS reproducible x86-64 kernel and UEFI loader")
