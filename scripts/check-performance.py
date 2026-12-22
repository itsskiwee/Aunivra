"""Compare QEMU scheduler and syscall timings against a local baseline."""
import argparse
import contextlib
import importlib.util
import io
import json
import platform
from pathlib import Path
import re
import statistics
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("scheduler_checks", ROOT / "scripts/check-scheduler.py")
checks = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checks)
PATTERN = re.compile(r"STRESS_METRICS switch=([0-9a-f]+) syscall=([0-9a-f]+)")


def environment():
    version = subprocess.check_output([checks.QEMU, "--version"], text=True).splitlines()[0]
    return {"host": platform.platform(), "qemu": version, "acceleration": "tcg"}


def measure(modes, runs, timeout):
    results = {}
    for mode in modes:
        samples = {"switch": [], "syscall": []}
        for _ in range(runs):
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                checks.exercise(mode, timeout, stress=True)
            match = PATTERN.search(output.getvalue())
            if not match:
                raise RuntimeError(f"No timing metrics for {mode}")
            for name, value in zip(samples, match.groups()):
                samples[name].append(int(value, 16))
        results[mode] = {name: int(statistics.median(values)) for name, values in samples.items()}
    return results


def main():
    parser = argparse.ArgumentParser()
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--record", type=Path, help="write a baseline file")
    action.add_argument("--baseline", type=Path, help="compare with a recorded baseline")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--max-regression-percent", type=float, default=25)
    parser.add_argument("--no-build", action="store_true")
    args = parser.parse_args()
    if args.runs < 1 or args.max_regression_percent < 0:
        parser.error("runs must be positive and tolerance must be nonnegative")
    if not args.no_build:
        checks.build()
    env = environment()
    baseline = None
    if args.baseline:
        baseline = json.loads(args.baseline.read_text(encoding="utf-8"))
        if baseline["environment"] != env:
            raise SystemExit("Baseline host or QEMU version differs")
    results = measure(("max", "uefi"), args.runs, 120)
    print(json.dumps(results, indent=2))
    if args.record:
        args.record.write_text(json.dumps({"environment": env, "metrics": results}, indent=2) + "\n",
                               encoding="utf-8")
        return
    failed = False
    for mode, metrics in results.items():
        for name, value in metrics.items():
            previous = baseline["metrics"][mode][name]
            if previous <= 0:
                raise SystemExit("Baseline metrics must be positive")
            if value > previous * (1 + args.max_regression_percent / 100):
                print(f"REGRESSION {mode} {name}: {previous} to {value}")
                failed = True
    if failed:
        sys.exit(1)
    print("PASS performance thresholds")


if __name__ == "__main__":
    main()
