# Aunivra development checklist

> Historical checkout audit. The default build and GUI requirements have changed. See the [current build instructions](../README.md) and [memory map](kernel-feature-roadmap.md).

Audit date: 2026-11-30. This is the working startup and feature-gap list for the
fresh checkout. Keep it aligned with the milestone records as work lands.

## 1. Unblock this checkout

- [x] Fix toolchain selection: pin the complete GNU-host toolchain using
  rustup's legacy toolchain-file format, which accepts the host tuple. Keep the
  component and target installation commands in the setup instructions.
- [x] Install/configure the pinned stable GNU-host Rust toolchain with the
  UEFI and `x86_64-unknown-none` targets, rustfmt and Clippy.
- [x] Install/configure the pinned nightly GNU-host toolchain with `rust-src`
  and Clippy for the custom i686 `build-std` target.
- [x] Confirm Python 3, QEMU, SeaBIOS and OVMF are available; configure
  `AUNIVRA_OVMF_CODE` for UEFI runs.
- [ ] Complete the full regression fixture suite. The release image and the
  shell/input checks pass; allocator/feature fixtures hit a Windows Application
  Control block while launching Cargo's generated build script (OS error 4551).

### Dependency inventory

- Rust workspace crates are local. The UEFI loader's only external direct
  Cargo dependency is `uefi` 0.41; `Cargo.lock` pins its transitive crates.
- Required developer tools: Rustup/Cargo, stable Rust targets, nightly Rust
  plus `rust-src`, Python 3, QEMU, SeaBIOS and OVMF firmware for UEFI testing.
- No Node.js, C/C++ compiler, Visual Studio linker, or external database is
  declared as a project dependency. The repo intends a GNU-host Rust toolchain
  to avoid the Visual Studio linker for host build scripts.

## 2. Finish and verify the current shell milestone

- [x] Reconcile the code inventory: the kernel-side keyboard command loop
  implements `help`, `ls`, `cd`, `pwd`, `cat`, `head`, `wc`, `echo`, `clear`,
  `run`, `exit`, `version`/`ver`, and `uptime`; the older milestone checkboxes
  did not reflect this implementation.
- [x] Keep the roadmap's first graphical shell as the intended product scope;
  the command loop is the current stepping stone, not the release UI.
- [x] Exercise interactive command input/output and the graphical controls on
  BIOS x86-64 and UEFI. QEMU screenshots and serial logs are emitted under
  `build/`; record the tested firmware/CPU/RAM and release artifact sizes in
  the milestone audit.
- [x] Verify filesystem edge cases through the shell: missing paths, a
  directory passed to `cat`, a malformed FAT chain, a 4 KiB file rejected at
  the 2 KiB command-output limit, and `/../../efi` staying within the boot
  volume. FAT16 and FAT32 checks pass on BIOS x86-64, BIOS i686 (FAT16), and
  UEFI; UEFI runtime reads use AHCI DMA.
- [x] Verify app launch, exact visible syscall payload, normal exit, return to
  the shell loop, and process memory reclamation on BIOS and UEFI. Fault and
  Ctrl+C recovery are covered by the existing user-process/input regressions.
- [x] Verify BIOS ATA PIO reads, UEFI boot-volume staging, and UEFI AHCI
  runtime reads while the shell is active.
- [ ] Run the existing boot, allocator, graphics, user-process and ELF
  regressions after shell changes; recheck BIOS at 32 MiB and retained memory
  against the 32 MiB budget. Shell/input checks pass; broader generated
  feature-fixture runs remain blocked by Windows Application Control error 4551.
- [x] Update the milestone audit and mark only demonstrated behavior complete.

## 3. Close first-release product gaps

- [x] Set first-release direction from the project vision: an owner-controlled
  graphical shell, while preserving the command shell as a development path.
- [x] Run the shell itself as a user process with keyboard focus. Launch it
  from the kernel shell with `run aunivra/shell.elf`; it supports `help`,
  `pwd`, `ls`, `cd`, `cat`, `run`, `echo`, `clear`, `version` and `exit`, then
  returns to the kernel shell. Its one child-app path resumes after normal
  exit, fault and Ctrl+C; recursive child launches remain unsupported.
- [x] Define and document the input user/kernel ABI, syscall error behavior,
  supported commands and filesystem limits. QEMU fixtures verify key delivery,
  pointer motion/button delivery, empty queue, bad pointer, and no-device
  results. Input-error reporting and broader CPU/firmware support claims remain
  bounded by the verified matrix below.
- [ ] Add an end-user boot/install path for the selected media: current artifact
  is a raw BIOS/UEFI disk/USB image; optical El Torito ISO is still future work.
- [x] Use the dual license already declared by the workspace and add the
  corresponding standard license texts.
- [x] Document contributor setup, build, run, verification, and firmware path
  for this Windows checkout.

## 4. Hardware compatibility and deferred platform work

- [ ] Test on representative physical BIOS and UEFI machines before claiming
  broad 2001–2026 hardware support; record exact hardware and exclusions.
- [ ] Add USB keyboard and mouse support for modern machines without usable
  PS/2 devices.
- [ ] Add storage support beyond the tested AHCI/ATA paths, especially NVMe
  and other controllers. The bounded reader parses FAT16 and FAT32; QEMU shell
  reads and malformed-chain handling pass on BIOS and UEFI. AHCI DMA supports
  x86-64; the i686 path remains primary-master ATA PIO.
- [ ] Evaluate older display fallbacks and formats: VGA text mode, 16-bit VBE,
  write combining and unusual GOP/VBE modes.
- [x] Expand i686 to the interactive command shell and graphical controls;
  user-mode applications, including the new shell, remain x86-64-only.
- [ ] Revisit UEFI low-memory behavior and validate on other firmware; current
  QEMU OVMF reaches the graphical shell at 64 MiB. A 32 MiB attempt produced no
  serial output, so it did not establish a boot failure stage; other firmware
  and physical-machine behavior remain unverified.

## Verified checkout inventory

- [x] Repository is on branch `main`, tracking `origin/main`; implementation
  changes are now present in the working tree.
- [x] Pinned toolchains are installed: Rust 1.99.0 GNU and nightly
  2026-11-17 GNU; Python 3.14.7; QEMU 11.1.1; OVMF at
  `C:\msys64\ucrt64\share\qemu\edk2-x86_64-code.fd`.
- [x] `cargo fmt --all -- --check`, `cargo check --workspace --release`, and
  `scripts/build-hybrid.ps1` pass after correcting the selector.
- [x] Shell window interaction, app return/reclamation, and user-event QEMU
  checks pass on BIOS and UEFI. The older full
  feature-fixture suites remain blocked because Windows Application Control
  rejected a generated host build script (OS error 4551).
