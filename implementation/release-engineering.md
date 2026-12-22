# Release engineering

## Versioning

Workspace versions follow semantic versioning. During `0.x`, the ABI may
evolve with documented changes. Preserve existing syscall meanings within ABI
v1. Change the ABI version when a breaking change is unavoidable. Release notes
should identify compatibility changes, supported profiles and known limits.

## Local release build

Use Python 3.11 or later and the pinned Windows Rust toolchains. Build into a new
or empty output directory.

```powershell
python scripts/release.py build --output build/releases/aunivra-0.1.0-dev
python scripts/release.py audit --report build/dependency-audit.json
```

The output includes hybrid, BIOS and tiny images, Cargo SBOM, license notices,
source references, a release manifest and SHA-256 checksums. The manifest
records the source commit and whether the working tree was dirty. A dirty build
is suitable for development evaluation. Release candidates should be built
from a reviewed clean commit. The SBOM covers the full locked Cargo workspace,
including build-time dependencies. It does not inventory the host toolchain.

To sign checksums with an existing GPG key, add `--sign-key KEY_ID` to the
build command. The builder verifies the detached signature. Distribute the
public key through a trusted channel. A signature covers all files listed in
`SHA256SUMS`. Signing is optional during development. The project has no
designated release key yet.

The root code is dual-licensed under MIT or Apache-2.0. Cargo dependencies keep
their upstream licenses. The workspace currently includes an MPL-2.0 `ucs2`
dependency and Unicode-3.0 data in `unicode-ident`. The builder copies license
files and links the exact registry sources. Review notices and changes before
distribution. The embedded SeaBIOS font is marked public domain in its source.
The audit queries OSV for the locked public registry versions. Review new
advisories and run a full security review before publishing.

## Acceptance

Run `python scripts/check-release.py` for the automated QEMU and build checks.
Run `python scripts/check-reproducible.py` for clean kernel and UEFI builds.
Release acceptance also requires the complete checklist, physical hardware
evidence, independent security review, long-duration runs and signed artifacts.
`python scripts/check-release.py --stable` refuses a stable release while
checklist items remain open. Long runs are started explicitly with
`scripts/check-endurance.py --seconds 86400 --mode both` and `--seconds 604800`.
Preserve logs, machine specifications and artifact checksums with the results.

The stable gate also requires a clean Git worktree and a reviewed evidence
manifest passed with `--evidence path/to/manifest.json`. The manifest is a JSON
object with entries named `physical_hardware`, `independent_security_review`,
`endurance_24h`, `endurance_168h` and `signed_release`. Each entry contains a
`path` relative to the manifest directory, the file's `sha256` and a `reviewer`
name. The gate checks file existence and hashes. Reviewers must establish that
the evidence actually covers the named requirement.
