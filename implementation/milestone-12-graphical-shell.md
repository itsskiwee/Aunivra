# Milestone 12: graphical shell

> Historical milestone. The kernel window and all GUI handlers have been removed. The text shells remain available. See the [current build instructions](../README.md) and [memory map](kernel-feature-roadmap.md).

Status: in progress. The kernel-side command shell and separately launchable
x86-64 user-mode shell both work, including the movable graphical window,
bounded read-only filesystem syscalls, and one nested child-app launch. QEMU
covers normal exit, child fault/Ctrl+C recovery and return to the user shell on
BIOS x86-64 and UEFI. Recursive launches and a general process scheduler remain
out of scope.

## Product contract

- Preserve the framebuffer console and bounded read-only FAT16/FAT32 command
  layer.
- Target x86-64 BIOS and UEFI; i686 must continue to boot.
- Keep one active user process and cooperative lifetime. Do not add
  preemption or a general scheduler as part of this milestone.
- Deliver a first graphical shell with keyboard focus, a pointer, one movable
  window and a small set of controls. The user shell can be launched from the
  kernel shell; `exit` returns to the kernel shell.
- Keep the 127-byte command line, 2 KiB file display limit, 64 KiB program
  image limit and 3 MiB framebuffer back buffer.

## Implemented in code

- Kernel-side command loop with bounded line editing, Enter, Backspace, and
  safe behavior when PS/2 input is unavailable.
- Commands: `help`, `ls`, `cd`, `pwd`, `cat`, `head`, `wc`, `run`, `echo`,
  `clear`, `exit`, `version`/`ver`, and `uptime`.
- Bounded FAT16/FAT32 directory lookup, listing, regular-file reads and path
  normalization. x86-64 uses AHCI DMA when available and falls back to
  primary-master ATA PIO; i686 uses ATA PIO.
- x86-64 user processes retain bounded, checked `write` and `exit` syscalls.
  `write` reaches the visible console and serial diagnostics.
- `crates/user-shell` is a no-std x86-64 ELF packaged as
  `AUNIVRA/SHELL.ELF`. Launch it with `run aunivra/shell.elf`. It supports
  `help`, `pwd`, `ls`, `cd`, `cat`, `run`, `echo`, `clear`, `version` and
  `exit`.
- Syscalls 3–5 provide bounded directory listing, file reads and directory
  checks; syscalls 6–7 clear the console and backspace; syscall 8 runs one child
  ELF and resumes the shell after its exit, fault or Ctrl+C. A separate kernel
  interrupt stack protects the parent syscall frame. Path buffers are at most
  127 bytes and the shell's file/listing buffer is 2 KiB. User processes share
  the supervisor-only kernel mapping window, so UEFI AHCI reads work while a
  user process is active.
- Syscall 2 polls one fixed-width `aunivra_boot_protocol::InputEvent` into a
  validated writable user range. It carries key make/break, extended-key,
  Shift/Ctrl/Alt, character, pointer delta and button state. Return values are
  0 for an event, 1 for an empty queue, 2 for no devices, 3 for an input error,
  and `u64::MAX` for a bad user buffer or unsupported syscall.
- A kernel-rendered 340×220 window overlays the console. QEMU verifies pointer
  drag, Help and Clear actions, minimize and restore, and continued shell input.
- The kernel retains a supervisor-only alias for its root page table after
  identity-map teardown, so later foreground app launches can safely build
  and reclaim user address spaces.
- With UEFI, `run` without a path reuses the bounded `INIT.ELF` image staged by
  the loader. The x86-64 AHCI backend also supports runtime directory and file
  reads after firmware services exit.

## Remaining work

- [x] Run the shell itself as a user process with keyboard focus. The kernel
  shell can launch it, and it returns to the kernel shell on `exit`.
- [x] Add one child-app launch and resume path. QEMU verifies user-shell
  recovery after a child exits normally, faults, or receives Ctrl+C; recursive
  child launches remain unsupported.
- [x] Add the graphical window, pointer cursor, drag behavior and working
  Help, Clear, minimize and restore controls. The input syscall dispatches
  pointer events to this shared UI while the user shell has keyboard focus.
- [x] Add syscall 2 for a user process to poll keyboard and pointer events;
  QEMU fixtures verify key delivery, pointer motion/button delivery, empty
  queue, bad-pointer and no-device return values with visible output. An
  input-error return fixture remains open.
- [x] Add checked read-only filesystem syscalls for the user shell and route
  pointer events to the shared GUI while the shell process has keyboard focus.
- [x] Add an x86-64 AHCI DMA path so directory and file commands work after
  firmware services exit; ATA PIO remains the fallback path.
- [x] Exercise file edge cases through the interactive shell on BIOS and
  UEFI, using FAT16 and FAT32 fixtures: missing paths,
  directories, a malformed FAT chain, a 4 KiB file rejected by the 2 KiB
  command-output limit, and traversal constrained to the root.
- [ ] Run the full boot, allocator, graphics and user-process regression
  matrix, including BIOS at 32 MiB, and update the measured memory budget.
- [x] Record screenshots, serial evidence, firmware/CPU/RAM settings,
  artifact sizes, memory figures and explicit exclusions in the audit.

## Verification completed 2026-11-30

- `python scripts/check-shell.py` passed the FAT16 release image on BIOS
  (`max` and `pentium2`) and QEMU UEFI, and a generated FAT32 image on BIOS
  x86-64 and UEFI. It sends
  `help`, `pwd`, `ls`/`cat` usage, and `run`; verifies the window drag, Clear,
  Help, minimize and restore; checks BIOS missing-path, directory and
  malformed-chain, large-file and traversal behavior on UEFI as well as BIOS;
  launches the user shell, checks `pwd`, `cd`, `ls`, `cat`, and `run`, then
  verifies parent-shell recovery after normal child exit, child fault and
  Ctrl+C, followed by `exit` to the kernel prompt with memory reclaimed. BIOS
  uses SeaBIOS, CPU
  `max`, 32 MiB. UEFI uses
  OVMF/Q35, 128 MiB. The test writes PPM screenshots and serial logs under
  `build/`.
- The same shell, graphical controls, BIOS storage edge cases and documented
  x86-64-only `run` response passed with the Pentium II QEMU model (i686 kernel,
  32 MiB). User processes are not implemented on i686.
- `python scripts/check-input-syscall.py` passed BIOS (`max`) and QEMU UEFI.
  Ring-3 fixtures verify key and pointer events (including motion and button
  state), empty queue, invalid output pointer, and no-device return values. The
  event fixtures run on BIOS and UEFI; no-device is tested with the BIOS 8042
  disabled. A key-code-filtered fixture verifies Ctrl+C returns the user
  process to the shell and reclaims its memory on BIOS and UEFI.
- `python scripts/check-user-process.py` passed the existing BIOS/UEFI user
  process regression: syscall output, normal exit, divide-fault recovery,
  supervisor-memory isolation, read-only executable pages, invalid/truncated/
  oversized ELF handling, and missing-file behavior.
- `cargo fmt --all -- --check`, `cargo check --workspace --release`, and the
  normal `scripts/build-hybrid.ps1` build passed. Clippy was attempted but
  Windows Application Control blocked generated build scripts with OS error
  4551.
- Current release artifacts: x86-64 kernel ELF 208,480 bytes, i686 kernel ELF
  60,152 bytes, UEFI loader 40,448 bytes, user-shell ELF 6,952 bytes, and
  hybrid image 15,728,640 bytes. QEMU reports 3,428,352 bytes of owned live
  memory after x86-64 BIOS teardown, 3,305,472 bytes after i686 BIOS teardown
  and 3,440,640 bytes after UEFI teardown, including four AHCI DMA pages; UEFI
  additionally reports 46,391,296 bytes of reclaimable loader memory. These
  are emulated measurements.
- The broader boot/allocator/graphics feature-fixture suite could not be rebuilt
  because Windows Application Control rejected a Cargo-generated host
  build-script executable (OS error 4551). No policy workaround was used.
- UEFI runtime `ls`/`cat` use the AHCI DMA backend after `ExitBootServices`.
