"""Check full and minimal x86-64 kernel sizes against a recorded baseline."""
import argparse
import importlib.util
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "build/kernel-size-target"
BASELINE = ROOT / "implementation/kernel-size-baseline.json"
spec = importlib.util.spec_from_file_location("pack_bios", ROOT / "scripts/pack-bios.py")
packing = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = packing
spec.loader.exec_module(packing)


def measure():
    sizes = {}
    for profile in ("full", "minimal"):
        target = TARGET / profile
        command = ["cargo", "rustc", "--release", "--locked", "-p", "aunivra-kernel", "--target",
                   "x86_64-unknown-none", "--target-dir", str(target)]
        if profile == "minimal":
            command.append("--no-default-features")
        subprocess.run([*command, "--", "-C", "relocation-model=static", "-C",
                        "link-arg=-Tcrates/kernel/linker.ld"], cwd=ROOT, check=True)
        elf = (target / "x86_64-unknown-none/release/aunivra-kernel").read_bytes()
        flat, _ = packing.flatten_kernel64(elf)
        sizes[profile] = {"elf_bytes": len(elf), "loaded_bytes": len(flat)}
    return sizes


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--record", action="store_true", help="replace the checked-in baseline")
    args = parser.parse_args()
    compiler = subprocess.check_output(["rustc", "--version"], cwd=ROOT, text=True).strip()
    sizes = measure()
    print(json.dumps(sizes, indent=2))
    if args.record:
        BASELINE.write_text(json.dumps({"compiler": compiler, "sizes": sizes}, indent=2) + "\n", encoding="utf-8")
        return
    baseline = json.loads(BASELINE.read_text(encoding="utf-8"))
    if compiler != baseline["compiler"]:
        raise SystemExit("Compiler differs from baseline. Review and record a new baseline after updating the toolchain.")
    for profile, metrics in sizes.items():
        for metric, value in metrics.items():
            previous = baseline["sizes"][profile][metric]
            limit = previous + max(4096, previous // 20)
            if value > limit:
                raise SystemExit(f"{profile} {metric} grew from {previous} to {value} (limit {limit})")
    print("PASS kernel size thresholds")


if __name__ == "__main__":
    main()
