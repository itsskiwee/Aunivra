"""Run local release checks and record outcomes. Stable releases require evidence."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
PYTHON = sys.executable
CHECKS = {
    "scheduler": [PYTHON, "scripts/check-scheduler.py", "--stress"],
    "persistence": [PYTHON, "scripts/check-persistence.py"],
    "nvme": [PYTHON, "scripts/check-nvme.py", "--no-build"],
    "virtio": [PYTHON, "scripts/check-virtio.py", "--no-build"],
    "network": [PYTHON, "scripts/check-network.py"],
    "network-loss": [PYTHON, "scripts/check-network.py", "--loss"],
    "interrupts": [PYTHON, "scripts/check-interrupts.py"],
    "protection": [PYTHON, "scripts/check-protection.py"],
    "verified-boot": [PYTHON, "scripts/check-verified-boot.py"],
    "secure-boot": [PYTHON, "scripts/check-secure-boot.py"],
    "security-parsers": ["cargo", "test", "--locked", "--manifest-path",
                         "tests/security-harness/Cargo.toml", "--target-dir", "build/security-harness-target"],
    "boot-validation": ["cargo", "test", "--locked", "-p", "aunivra-boot-protocol", "--lib"],
    "security-boundaries": [PYTHON, "scripts/check-security-boundaries.py"],
    "idle": [PYTHON, "scripts/check-idle.py"],
    "minimal": [PYTHON, "scripts/check-minimal.py"],
    "libc": [PYTHON, "scripts/check-libc.py"],
    "allocator": [PYTHON, "scripts/check-allocator.py"],
    "platform": [PYTHON, "scripts/check-platform.py"],
    "endurance-smoke": [PYTHON, "scripts/check-endurance.py", "--seconds", "15", "--mode", "both"],
    "reproducible": [PYTHON, "scripts/check-reproducible.py"],
    "release-image": [PYTHON, "scripts/check-release-image.py"],
    "dependency-audit": [PYTHON, "scripts/release.py", "audit"],
}
EXTENDED = {"reproducible", "release-image"}
OPTIONAL_TOOLS = {"secure-boot"}
EVIDENCE = {"physical_hardware", "independent_security_review", "endurance_24h", "endurance_168h", "signed_release"}


def sha256(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def stable_gate(evidence):
    checklist = (ROOT / "implementation/master-development-checklist.md").read_text(encoding="utf-8")
    open_items = re.findall(r"^- \[ \] (.+)$", checklist, re.MULTILINE)
    problems = []
    if open_items:
        problems.append(f"{len(open_items)} checklist items remain open")
    if subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT, text=True).strip():
        problems.append("working tree is not clean")
    if not evidence:
        problems.append("evidence manifest is required")
    else:
        manifest = json.loads(evidence.read_text(encoding="utf-8"))
        for key in sorted(EVIDENCE):
            entry = manifest.get(key, {})
            path = (evidence.parent / entry.get("path", "")).resolve()
            if (not entry.get("reviewer") or not path.is_relative_to(evidence.parent.resolve())
                    or not path.is_file() or sha256(path) != entry.get("sha256")):
                problems.append(f"missing or invalid evidence for {key}")
    if problems:
        raise SystemExit("Stable release blocked\n" + "\n".join(problems))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stable", action="store_true", help="require all checklist and external evidence gates")
    parser.add_argument("--evidence", type=Path, help="reviewed evidence manifest for a stable release")
    parser.add_argument("--only", choices=CHECKS, action="append", help="run selected checks")
    parser.add_argument("--extended", action="store_true", help="include clean reproducibility builds")
    parser.add_argument("--output", type=Path, default=ROOT / "build/release-checks")
    args = parser.parse_args()
    if args.stable:
        if args.only:
            parser.error("--stable cannot be combined with --only")
        stable_gate(args.evidence)
    names = args.only or [name for name in CHECKS
                          if (args.extended or args.stable or name not in EXTENDED)
                          and (args.stable or name not in OPTIONAL_TOOLS)]
    if args.output.exists() and any(args.output.iterdir()):
        parser.error("output directory must be empty or absent")
    args.output.mkdir(parents=True, exist_ok=True)
    results = []
    for name in names:
        started = time.monotonic()
        log = args.output / f"{name}.log"
        print(f"Running {name}", flush=True)
        try:
            with log.open("w", encoding="utf-8") as output:
                result = subprocess.run(CHECKS[name], cwd=ROOT, stdout=output, stderr=subprocess.STDOUT, timeout=1800)
            code = result.returncode
        except (OSError, subprocess.TimeoutExpired) as error:
            code = -1
            with log.open("a", encoding="utf-8") as output:
                output.write(f"\n{error}\n")
        results.append({"name": name, "exit_code": code, "seconds": round(time.monotonic() - started, 2),
                        "log": log.name, "sha256": sha256(log)})
        print(f"{'PASS' if code == 0 else 'FAIL'} {name}", flush=True)
    report = {"checked_at": datetime.now(timezone.utc).isoformat(), "stable_gate": args.stable, "results": results}
    (args.output / "results.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    if any(r["exit_code"] for r in results):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
