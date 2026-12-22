"""Generate a Cargo SBOM, audit public dependencies, or assemble a local release."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
import urllib.request

ROOT = Path(__file__).resolve().parents[1]


def run(command):
    subprocess.run(command, cwd=ROOT, check=True)


def capture(command):
    return subprocess.check_output(command, cwd=ROOT, text=True, encoding="utf-8").strip()


def metadata():
    return json.loads(capture(["cargo", "metadata", "--locked", "--format-version", "1"]))


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def sbom(meta):
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    checksums = {(p["name"], p["version"], p.get("source")): p.get("checksum")
                 for p in lock["package"]}
    packages = sorted(meta["packages"], key=lambda p: (p["name"], p["version"], p["source"] or ""))
    refs = {p["id"]: f"pkg:cargo/{p['name']}@{p['version']}" for p in packages}
    if len(set(refs.values())) != len(refs):
        raise ValueError("duplicate package name/version from different sources")
    components = []
    for p in packages:
        ref = refs[p["id"]]
        item = {"type": "library" if p["source"] else "application", "name": p["name"],
                "version": p["version"], "bom-ref": ref, "purl": ref}
        if p.get("license"):
            item["licenses"] = [{"expression": p["license"]}]
        checksum = checksums.get((p["name"], p["version"], p["source"]))
        if checksum:
            item["hashes"] = [{"alg": "SHA-256", "content": checksum}]
        components.append(item)
    dependencies = [{"ref": refs[n["id"]], "dependsOn": sorted({refs[d["pkg"]] for d in n["deps"]})}
                    for n in meta["resolve"]["nodes"]]
    return {"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
            "components": components, "dependencies": sorted(dependencies, key=lambda d: d["ref"])}


def audit(meta):
    packages = sorted((p["name"], p["version"]) for p in meta["packages"]
                      if (p["source"] or "").startswith("registry+"))
    if not packages:
        return []
    queries = [{"package": {"name": name, "ecosystem": "crates.io"}, "version": version}
               for name, version in packages]
    req = urllib.request.Request("https://api.osv.dev/v1/querybatch",
                                 data=json.dumps({"queries": queries}).encode(),
                                 headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=60) as response:
        results = json.load(response)["results"]
    if len(results) != len(packages):
        raise ValueError("incomplete OSV response")
    return [{"name": name, "version": version, "advisories": sorted(v["id"] for v in result.get("vulns", []))}
            for (name, version), result in zip(packages, results) if result.get("vulns")]


def pack_data_image(path):
    target = "target/x86_64-unknown-none/release/"
    run([sys.executable, "scripts/pack-hybrid.py", "--loader", target + "aunivra-loader-bios",
         "--kernel64", target + "aunivra-kernel", "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
         "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
         "--kernel-elf", target + "aunivra-kernel", "--user-elf", "build/INIT.ELF",
         "--extra-file", "SHELL.ELF=" + target + "aunivra-user-shell",
         "--extra-file", "NET.ELF=" + target + "aunivra-net", "--data-volume", "--output", str(path)])


def license_notices(stage, meta):
    for name in ("LICENSE-MIT", "LICENSE-APACHE"):
        shutil.copyfile(ROOT / name, stage / name)
    lines = ["Aunivra third-party Cargo packages", ""]
    for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
        if not (p["source"] or "").startswith("registry+"):
            continue
        directory = Path(p["manifest_path"]).parent
        licenses = sorted(f for f in directory.iterdir() if f.is_file() and
                          f.name.upper().startswith(("LICENSE", "COPYING", "NOTICE")))
        if p.get("license_file"):
            licenses = sorted(set(licenses + [directory / p["license_file"]]))
        if not p.get("license") or not licenses:
            raise ValueError(f"Missing license information for {p['name']}")
        dest = stage / "third-party" / f"{p['name']}-{p['version']}"
        dest.mkdir(parents=True)
        for f in licenses:
            shutil.copyfile(f, dest / f.name)
        lines.append(f"{p['name']} {p['version']}: {p['license']}")
        lines.append(f"Source: https://crates.io/crates/{p['name']}/{p['version']}")
    lines.append("\nThe embedded SeaBIOS VGA font has a public-domain notice in graphics.rs.")
    (stage / "THIRD-PARTY-NOTICES.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")


def build(output, skip_build, sign_key):
    if output.exists() and any(output.iterdir()):
        raise SystemExit("Release output must be absent or empty")
    if not skip_build:
        for script, args in (("build-hybrid.ps1", []), ("build-tiny.ps1", []),
                             ("build-tiny.ps1", ["-Expanded"])):
            run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "scripts/" + script, *args])
    meta = metadata()
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
    # Assemble in a temporary directory so a failed build never appears complete.
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="aunivra-release-", dir=output.parent) as tmp:
        stage = Path(tmp) / "release"
        stage.mkdir()
        for name in ("aunivra-hybrid.img", "aunivra-bios.img", "aunivra-tiny.img", "aunivra-tiny.rom",
                     "aunivra-expanded.img", "aunivra-expanded.rom"):
            shutil.copyfile(ROOT / "build" / name, stage / name)
        pack_data_image(stage / "aunivra-hybrid-data.img")
        license_notices(stage, meta)
        write_json(stage / "bom.cdx.json", sbom(meta))
        write_json(stage / "release.json", {"version": version, "commit": capture(["git", "rev-parse", "HEAD"]),
                   "working_tree_dirty": bool(capture(["git", "status", "--porcelain"]))})
        files = sorted(p for p in stage.rglob("*") if p.is_file())
        sums = stage / "SHA256SUMS"
        sums.write_text("".join(f"{digest(p)}  {p.relative_to(stage).as_posix()}\n" for p in files), encoding="ascii", newline="\n")
        if sign_key:
            run(["gpg", "--batch", "--yes", "--local-user", sign_key, "--armor", "--detach-sign", str(sums)])
            run(["gpg", "--verify", str(sums) + ".asc", str(sums)])
        if output.exists():
            output.rmdir()
        shutil.move(str(stage), str(output))
    print(f"Release assembled at {output}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    b = sub.add_parser("sbom")
    b.add_argument("output", type=Path)
    a = sub.add_parser("audit")
    a.add_argument("--report", type=Path)
    r = sub.add_parser("build")
    r.add_argument("--output", type=Path, required=True)
    r.add_argument("--skip-build", action="store_true")
    r.add_argument("--sign-key", help="GPG key ID for signing SHA256SUMS")
    args = parser.parse_args()
    if args.action == "sbom":
        write_json(args.output, sbom(metadata()))
    elif args.action == "audit":
        findings = audit(metadata())
        report = {"checked_at": datetime.now(timezone.utc).isoformat(), "source": "https://osv.dev/",
                  "scope": "locked registry packages in workspace", "findings": findings}
        if args.report:
            write_json(args.report, report)
        print(json.dumps(report, indent=2))
        if findings:
            raise SystemExit(1)
    else:
        build(args.output.resolve(), args.skip_build, args.sign_key)


if __name__ == "__main__":
    main()
