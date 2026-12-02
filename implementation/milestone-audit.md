# Aunivra milestone audit

19 November 2026. The Milestone 7 closure check extends the source state from commit `e9e204b` with the allocator, ownership-reporting and test changes documented below. Builds and QEMU tests used the repository's `target` and `build` directories. Physical hardware was outside this run.

## Milestone checklist

| Milestone | Status and evidence boundary |
|---|---|
| 0 · Repository foundation | **Complete.** Workspace, pinned toolchains, linker/target configuration, Windows build and run scripts, serial capture, size reporting, and host prerequisites are documented. Python, QEMU and OVMF setup is recorded below. |
| 1 · UEFI x86-64 | **Complete for QEMU bring-up.** Rust loader, ELF validation, high-half kernel, guarded stack, memory-map handoff, panic path, and invalid-image fixtures are present and verified. The kernel now enters an interrupt-driven idle loop rather than emitting the original `HALT` marker. Peak boot allocation and TSC timing measurements were not taken. |
| 2 · BIOS x86-64 | **Complete for QEMU bring-up.** SeaBIOS boot at 32 MiB, E820 handoff, CPUID selection and BIOS read-error handling are verified. The BIOS image uses flat payloads produced from ELF at build time. |
| 3 · i686 | **Complete for QEMU bring-up.** The custom soft-float target, two-level paging, shared handoff and CPUID-selected path are verified with the Pentium II model. Physical machines remain untested. |
| 4 · Initial framebuffer console | **Complete for GOP/VBE initial console scope.** 8×16 font, framebuffer bounds checks, scrolling and serial output are verified. VGA text fallback, 16-bit pixel formats, back buffer, dirty-region copies and write combining remain outside this milestone's delivered scope. |
| 5 · Hybrid boot image | **Complete for raw disk/USB image scope.** The 15 MiB MBR disk image contains BIOS payloads and a FAT16 EFI partition with the fallback loader and has booted in both QEMU firmware paths. Physical USB boot is unverified. El Torito optical boot is a separate future format. |
| 6 · Handoff memory accounting | **Complete for tracked handoff allocations.** Handoff and post-teardown live-allocation reporting are measured. BIOS low-memory scratch and loader areas remain conservatively reserved. The current UEFI allocator returns 36 KiB of BootInfo/map backing plus the classified LoaderReclaimable ranges after teardown; BIOS reported no eligible ranges to reclaim. See the Milestone 7 record for the budget measurement. |
| 7 · Physical page allocation | **Complete for allocator correctness and steady-state ownership in the tested QEMU scope.** Dedicated fixtures cover overflow, alignment, overlap, exhaustion, invalid/double frees, fragmentation, range capacity, reserved-range exclusion, delayed BootInfo/LoaderReclaimable reclamation, and the i686 4 GiB limit. Kernel-owned steady-state memory is below 3.2 MiB on all three paths. Physical-machine validation and UEFI firmware behavior below 64 MiB remain unverified. |
| 8 · Exceptions, interrupts and timer | **Verified in QEMU for single-CPU xAPIC routing and BIOS PIC fallback.** ACPI MADT routing survives identity-map teardown. #UD, #GP error-code, and stack-induced #DF frames are checked on BIOS x86-64, BIOS i686, and UEFI. Timer delivery/EOI, unexpected vector 0x23, and spurious interrupt returns are exercised on those paths. Both BIOS CPU paths also pass with ACPI disabled and the 8259 PIC selected. Physical hardware and UEFI PIC fallback remain unverified. |
| 9 · Input and events | **Verified for standard PS/2 devices in QEMU.** IRQ1 keyboard and IRQ12 relative pointer events share a bounded FIFO. The suite checks idle wakeup, keyboard errors, overflow and recovery, mouse movement and button changes on all three boot paths, plus boot without an 8042. USB and physical hardware remain untested. |
| 10 · Framebuffer graphics | **Complete for the specified 24/32-bit GOP/VBE scope.** The kernel allocates 768 tracked pages for a 1024×768 RGB back buffer, maps it before identity teardown, and flushes a clipped dirty bounding rectangle without reading video memory. QEMU fixture checks cover pixels, fills, bitmaps, edge clipping, all four RGB/BGR layouts, scrolling, BIOS VBE x86-64/i686 and UEFI GOP. 16-bit VBE, VGA text fallback, write combining and physical-machine coverage remain deferred. |
| 11 · User processes and files | **Complete for x86-64 BIOS and UEFI QEMU.** One validated `AUNIVRA/INIT.ELF` runs isolated at ring 3, writes and exits through `int 0x80`, and is recovered/reclaimed after user faults. BIOS reads FAT16/FAT32 MBR volumes through ATA PIO or AHCI; UEFI stages the launch file before ExitBootServices. The acceptance matrix is in [milestone-11-readiness.md](milestone-11-readiness.md). i686 does not launch a user process. |
| 12 · Graphical shell | **In progress.** The movable window and kernel shell pass BIOS x86-64, i686 and UEFI QEMU checks. The separately launchable x86-64 user shell and bounded filesystem syscalls pass BIOS and UEFI; one child ELF can exit, fault or receive Ctrl+C and return to the shell with memory reclaimed. Recursive launches, NVMe support, physical-machine coverage and the Windows-blocked full feature-fixture regressions remain open. See [the milestone plan](milestone-12-graphical-shell.md). |

Milestones 0–11 are complete within these stated boundaries. Milestones 7–9 are verified within the QEMU limits above. Later work includes USB keyboard and mouse, storage drivers beyond the boot device, and physical validation across the hardware matrix.

## Verification results

- `cargo fmt --all -- --check` passed. Release Clippy with `-D warnings` passed for the x86-64 kernel, UEFI loader, BIOS loader, and custom i686 kernel.
- `python scripts/check-boot.py` passed on QEMU TCG with a 64 MiB translation cache: SeaBIOS `pc`, 32 MiB, `max` and `pentium2`; OVMF `q35`, 128 MiB. The suite confirmed `INTERRUPT_CONTROLLER=APIC`, timer ticks and repeated heartbeats (confirming continued delivery after EOI), keyboard/mouse delivery, and idle wakeup on all three paths.
- The suite's exception fixtures reported #UD vector 6 with a zero error slot, #GP vector 13 with selector error code `0x38`, and #DF vector 8 after inducing a fault while stacking #PF. The #GP fixture uses selector `0x38` because the user-mode GDT now occupies descriptors `0x28` and `0x30`. The double-fault frame's IP was reported on both x64 and i686. The unexpected vector 0x23 fixture reported its actual vector and error slot on all three paths. APIC spurious-vector return was exercised on the APIC paths; PIC IRQ7/IRQ15 spurious returns were exercised in fallback mode.
- With ACPI disabled, both BIOS CPU paths selected `INTERRUPT_CONTROLLER=PIC`; each passed timer heartbeat and the same input/spurious-interrupt fixture. UEFI PIC fallback and physical hardware were not tested.
- `python scripts/check-allocator.py` passed the allocator fixture and ownership checks on BIOS x86-64 and i686 at 32 MiB, and UEFI at 64 MiB. The OVMF 32 MiB attempt produced no kernel serial output. Allocator cases include arithmetic overflow, inward alignment, sorted/non-overlapping map validation across all types, upper bounds and exhaustion, invalid/double frees, split/rejoin, range capacity, reserved exclusion, delayed reclamation and i686 address clipping. `cargo fmt --all -- --check` and release Clippy with `-D warnings` passed for x86-64 and i686 with the fixture enabled.
- The remaining `check-boot.py` cases passed: BIOS without an 8042, BIOS without COM1, E820 exact/overflow, and invalid BIOS stage-2/kernel reads.
- The earlier `build/check-scancodes-before.log` failure was the lowercase `c` framebuffer assertion after the idle-edge sequence. The idle/STI handoff itself completed; the failure came from Print Screen's extended fake Shift bytes changing decoder Shift state. The updated decoder ignores those bytes. The full suite passed, and the idle-edge plus scan-code path passed once more on each of the three boot paths.
- The first suite launch could not start QEMU because its default 1 GiB TCG cache exceeded this Windows host's paging-file limit. The test runner now requests `-accel tcg,tb-size=64`; the complete suite then passed.
- `scripts/check-invalid-elf.ps1` passed all 12 missing, malformed, truncated, oversized, and invalid-kernel fixtures. The UEFI panic fixture printed `AUNIVRA: PANIC` and exited QEMU with code 5. The normal release build was restored afterward.
- Milestone 11: `python scripts/check-user-process.py` passed BIOS x86-64 (`max`, 32 MiB) and OVMF UEFI (128 MiB). Both paths pass user syscall output/exit, divide-fault and supervisor-access recovery, write-to-read-only-code faulting, malformed and truncated ELF rejection, and allocator cleanup. BIOS also passes missing and oversized image cases; UEFI rejects the oversized image in the loader before handoff. `python scripts/check-boot.py` passed again after adding the ring-3 GDT and syscall gate, including #GP, #UD, #DF, interrupt/input, PIC fallback and BIOS error-path cases. Formatting, workspace release check and `git diff --check` pass. The test scripts leave variant images in `build`; run `scripts/build-hybrid.ps1` to restore the standard image.

## Milestone 7 closure · Physical page allocation (2026-11-19)

- The allocator accepts only page-aligned interiors of validated usable ranges.
  It rejects arithmetic overflow, eligible-range overlap and range-table
  exhaustion. Firmware-reserved, framebuffer/device, kernel, stack and active
  loader page-table ranges are not inserted as usable. The boot map is already
  checked for overlap across every type before allocator initialization.
- BootInfo and UEFI LoaderReclaimable ranges are held pending. The kernel
  removes the identity map before returning those ranges; boot-info and memory
  map contents are not read afterward. BIOS QEMU maps did not expose any
  LoaderReclaimable ranges. The fixtures verify the range is unavailable before
  the reclaim call and allocatable afterward.
- `python scripts/check-allocator.py` rebuilt the fixture image and passed on
  SeaBIOS x86-64 (`max`, 32 MiB), SeaBIOS i686 (`pentium2`, 32 MiB), and OVMF
  UEFI (64 MiB). Measured handoff-owned bytes were 221,184, 184,320 and
  225,280, 184,320 and 245,760. Steady-state owned bytes were 3,334,144,
  3,309,568 and 3,330,048, all under the 32 MiB Aunivra ownership budget.
- UEFI classified 46,305,280 bytes as LoaderReclaimable and returned 46,342,144
  bytes after handoff (including 36 KiB of BootInfo/memory-map backing).
  These temporary firmware/loader pages are reported separately from retained
  Aunivra ownership. The OVMF 32 MiB attempt timed out without kernel serial
  output, so the test does not show that this firmware can boot at 32 MiB; a
  different OVMF build or physical UEFI firmware may behave differently.
- This closes allocator correctness and the steady-state Aunivra memory-budget
  gate for the tested QEMU configurations. Physical hardware, the firmware
  transient footprint as a whole, and UEFI boot below 64 MiB remain outside the
  verified result.

| Release artifact | Bytes |
|---|---:|
| x86-64 kernel ELF | 41,888 |
| i686 kernel ELF | 39,624 |
| BIOS x86-64 flat kernel payload | 80,633 |
| BIOS i686 flat kernel payload | 76,505 |
| UEFI loader PE | 36,864 |
| BIOS loader ELF | 8,800 |
| BIOS stage 2 on disk | 4,420 |
| BIOS disk | 1,474,560 |
| Hybrid disk | 15,728,640 |

| Boot path | Tracked owned handoff | Image, stack and reachable page tables after teardown | Reclaimed |
|---|---:|---:|---:|
| BIOS x86-64 (`max`) | 192 KiB | 156 KiB | 0 |
| BIOS i686 (`pentium2`) | 152 KiB | 132 KiB | 0 |
| UEFI x86-64 | 212 KiB | 148 KiB | 36 KiB |

These figures cover the allocations identified by the serial accounting at that audit point. The APIC mapping adds live page-table space. Later allocator ownership and memory-budget results are recorded in the Milestone 7 closure section below. TSC timings remain unverified.
The table above predates Milestone 10's 3 MiB runtime buffer; the current
`GRAPHICS_MEMORY` and `MEMORY_AFTER_TEARDOWN` lines below include it.

## Milestone 10 · Framebuffer graphics (2026-11-19)

- The renderer allocates 768 pages (3,145,728 bytes) through the kernel page
  allocator, maps them into a fixed writable kernel range before identity-map
  teardown, and stores packed RGB pixels there. Allocation tracking now records
  live runs and rejects a page that is freed twice.
- Pixel, clipped rectangle, and row-major MSB-first monochrome bitmap APIs draw
  into the RAM surface. A bounding dirty rectangle is copied with volatile
  writes using validated pitch and the selected RGB/BGR 24/32-bit layout. The
  renderer never reads framebuffer memory. Graphics buffer bytes, page count,
  allocator live bytes and total live kernel ownership are printed over serial.
- `cargo fmt --all -- --check` and release Clippy with `-D warnings` passed for
  x86-64 and i686. `scripts/build-hybrid.ps1 -TestGraphics` built the fixture.
  `python scripts/check-graphics.py` passed on SeaBIOS x86-64 (`max`, 32 MiB),
  SeaBIOS i686 (`pentium2`, 32 MiB), and OVMF UEFI (128 MiB). The fixture checks
  exact red/green/blue/white/black/yellow screenshot pixels for pixel, rectangle,
  bitmap, and clipped-edge writes; it also checks rejection of a short bitmap.
  Startup checks the RGBX, BGRX, RGB888 and BGR888 conversion paths. The normal
  image also passed console echo, wrapping, backspace and scrolling on all three
  boot paths. This is QEMU coverage; physical displays remain untested.
- The tested modes were BIOS VBE 1024×768×24 and UEFI GOP 1024×768×32. VGA text
  fallback, 16-bit VBE modes, write combining and other physical modes remain
  outside this milestone.

| Release artifact | Bytes |
|---|---:|
| x86-64 kernel ELF | 46,032 |
| i686 kernel ELF | 43,744 |
| BIOS x86-64 flat payload | 88,825 |
| BIOS i686 flat payload | 84,697 |
| UEFI loader PE | 36,864 |
| Normal hybrid disk image | 15,728,640 |

The post-teardown `owned_total` includes the kernel image, stack, active page
tables and graphics buffer. QEMU reported 3,321,856 bytes for BIOS x86-64,
3,289,088 bytes for BIOS i686, and 3,317,760 bytes for UEFI. These are steady
live allocations, not peak boot RAM; loader scratch/reservations and physical
machine behavior remain outside these measurements.

## Windows setup

The `rust-toolchain` file pins the GNU Windows host. Install the stable and
nightly components and targets from the repository root in PowerShell:

```powershell
rustup toolchain install 1.99.0-x86_64-pc-windows-gnu --profile minimal --target x86_64-unknown-none --target x86_64-unknown-uefi --component rustfmt --component clippy
rustup toolchain install nightly-2026-11-17-x86_64-pc-windows-gnu --profile minimal --component rust-src --component clippy
rustup target list --installed --toolchain 1.99.0-x86_64-pc-windows-gnu
python --version
qemu-system-x86_64.exe --version
$env:AUNIVRA_OVMF_CODE = 'C:\msys64\ucrt64\share\qemu\edk2-x86_64-code.fd'
Test-Path -LiteralPath $env:AUNIVRA_OVMF_CODE
```

On a new Windows host, install [Rustup](https://rustup.rs/), [Python for Windows](https://www.python.org/downloads/windows/) with `python` on PATH, and [MSYS2](https://www.msys2.org/). Install QEMU and its EDK2 firmware in the MSYS2 UCRT64 shell after updating MSYS2:

```powershell
pacman -S mingw-w64-ucrt-x86_64-qemu
```

For this checkout, Rustup 1.29.3, Rust 1.99.0 GNU, nightly 2026-11-17 GNU,
Python 3.14.7, and QEMU 11.1.1 were available on 2026-11-30. OVMF is
`C:\msys64\ucrt64\share\qemu\edk2-x86_64-code.fd`. Format, release check,
Clippy, hybrid build, BIOS/UEFI shell interaction, and BIOS/UEFI input-syscall
checks passed. Full feature-fixture builds encountered Windows Application
Control error 4551 while launching a generated Cargo build script.

## Milestone 12 verification · 2026-11-30

- `python scripts/check-shell.py` passed on SeaBIOS x86-64 (`max`, 32 MiB),
  SeaBIOS i686 (`pentium2`, 32 MiB), and QEMU Q35/OVMF UEFI (128 MiB) using the
  FAT16 release image. Its generated FAT32 image also passed BIOS x86-64 and
  UEFI. Checks cover visible command output, BIOS disk reads, UEFI AHCI runtime
  reads, staged demo launch, pointer drag, Help/Clear, minimize/restore, missing
  paths, directory errors, malformed FAT chains, oversized-file rejection,
  root-confined traversal, app return and process-memory reclamation. It also
  launches the x86-64 user shell and verifies `pwd`, `cd`, `ls`, `cat` of a
  short fixture file, nested `run`, child normal exit/fault/Ctrl+C recovery,
  `exit`, and return to the kernel prompt. PPM
  screenshots and serial logs are
  generated under `build/` (`shell-max.ppm` / `shell-max.log`,
  `shell-uefi.ppm` / `shell-uefi.log`).
- The shell, window controls and BIOS filesystem edge cases also passed on the
  Pentium II QEMU model with the i686 kernel at 32 MiB. User applications
  remain x86-64-only.
- `python scripts/check-input-syscall.py` passed on both paths. Ring-3 fixtures
  verified key delivery, pointer delivery with nonzero X motion and a pressed
  button, empty queue, and invalid user buffer through syscall 2 on BIOS and
  UEFI. The no-device result passed on BIOS with the 8042 disabled. Ctrl+C
  interruption returned the ring-3 fixture and reclaimed memory on both paths.
- `python scripts/check-user-process.py` passed the current BIOS/UEFI user
  process regressions: normal syscall/exit, divide-fault recovery, supervisor
  isolation, read-only code, malformed ELF, oversized image and missing file.
- `cargo fmt --all -- --check`, `cargo check --workspace --release`, and
  `scripts/build-hybrid.ps1` passed. Clippy was attempted but Windows
  Application Control blocked generated build scripts with OS error 4551.
  Current sizes: x86-64 kernel ELF 208,480 bytes; i686 kernel ELF 60,152
  bytes; UEFI loader 40,448 bytes; user-shell ELF 6,952 bytes; hybrid disk
  image 15,728,640 bytes.
- QEMU's measured steady owned memory is 3,428,352 bytes on x86-64 BIOS,
  3,305,472 bytes on i686 BIOS and 3,440,640 bytes on UEFI, including the four
  AHCI DMA pages on UEFI. The UEFI
  loader also reported 46,391,296 bytes of reclaimable loader memory. These
  are emulated values, not physical-hardware guarantees.
- The user shell is an x86-64 user ELF, launched from the kernel prompt with
  `run aunivra/shell.elf`; it returns to the kernel shell on `exit`. Launching
  recursive child launches remain unsupported. Broader malformed-filesystem
  coverage, USB input, NVMe and other storage controllers,
  legacy-display fallback, and physical-machine coverage. The
  bounded storage parser accepts FAT16/FAT32; BIOS shell checks pass on both
  formats, and UEFI runtime reads pass through AHCI on both.
  OVMF reaches the graphical shell at 64 MiB; a 32 MiB attempt produced no
  serial output, so its failure stage is unknown. Full feature fixtures
  are blocked by Windows Application Control error 4551.

## Verification process

From the repository root in PowerShell, configure OVMF as above and build the fixtures before the release image.

```powershell
cargo fmt --all -- --check
python scripts/check-allocator.py
.\scripts\build-hybrid.ps1 -TestInput
.\scripts\build-hybrid.ps1 -TestException
.\scripts\build-hybrid.ps1 -TestExceptionError
.\scripts\build-hybrid.ps1 -TestDoubleFault
.\scripts\build-hybrid.ps1 -TestUnexpectedIrq
.\scripts\build-bios.ps1 -TestE820 exact
.\scripts\build-bios.ps1 -TestE820 overflow
.\scripts\build-hybrid.ps1
python scripts/check-boot.py
.\scripts\check-invalid-elf.ps1
```

Run the UEFI panic test separately. Expect `AUNIVRA: PANIC` and QEMU exit code 5. Rebuild the normal artifacts afterward if using the same build directory.

```powershell
.\scripts\build.ps1 -TestPanic
.\scripts\run-uefi.ps1 -Headless
$LASTEXITCODE
.\scripts\build.ps1
```

For each open milestone, record the source revision, commands, firmware/CPU/RAM settings, serial or framebuffer evidence, artifact sizes, memory measurements and exclusions in the implementation plan. The user-process implementation and its dependencies, ABI, limits and tests are recorded in [milestone-11-readiness.md](milestone-11-readiness.md).
