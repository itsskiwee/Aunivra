# Aunivra

A small x86 operating system written in Rust, dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). The implementation plan and boot contract are in [implementation/README.md](implementation/README.md).

For the fresh-checkout setup list and audited feature gaps, see the [development checklist](implementation/development-checklist.md).

For the proposed 32 KiB ancient-hardware target and low-memory build phases, see the [low-memory implementation plan](implementation/32k-ancient-hardware-plan.md).

For the staged core, storage, networking, audio, process, platform, and release roadmap, see the [kernel feature roadmap](implementation/kernel-feature-roadmap.md).

## Current stage

Milestones 0–11 are complete within their documented QEMU scope. Milestone 12 is in progress: a no-std x86-64 user shell can be launched from the kernel shell, reads the boot volume through bounded syscalls, receives keyboard focus, and returns to the kernel shell on `exit`. The shared graphical window remains active. Child-app launch/resume and physical-machine testing remain open. See the [development checklist](implementation/development-checklist.md), [milestone audit](implementation/milestone-audit.md) and [graphical-shell plan](implementation/milestone-12-graphical-shell.md).

The current 15 MiB raw MBR disk image boots through BIOS or UEFI. BIOS selects x86-64 or i686 using CPUID; UEFI loads the fallback EFI application from the FAT16 EFI System Partition. The bounded read-only kernel filesystem reader handles FAT16 and FAT32. x86-64 uses AHCI DMA when available, with primary-master ATA LBA28 PIO as a fallback. The kernel routes the PIT timer and PS/2 input through the Local APIC and IOAPIC discovered via ACPI, with an 8259 PIC fallback. Keyboard events use IRQ1 and mouse events use IRQ12. A 15-event FIFO delivers key presses, releases, relative pointer movement and button state to the main loop. The CPU sleeps when the queue is empty.

The console renders through a 1024×768, 32-bit RAM back buffer allocated from tracked physical pages. It clips pixel, rectangle, and monochrome bitmap operations to the surface, then copies only the dirty bounding rectangle to the framebuffer. It supports the four 24-bit and 32-bit RGB/BGR layouts and redraws changed cells when scrolling. VGA text fallback, 16-bit pixel formats, and write combining remain future work.

## Memory so far

The 3 MiB graphics buffer uses 768 allocator-owned pages; its page-table pages are included in the live page-table total. `GRAPHICS_MEMORY` and `MEMORY_AFTER_TEARDOWN` report the buffer, live allocation, and total kernel-owned memory. QEMU verification covers BIOS x86-64, BIOS i686, and UEFI at their selected 24-bit and 32-bit modes.

The physical page allocator tracks live allocations and rejects double frees. Its QEMU fixtures cover range validation, exhaustion, fragmentation, reclamation, and i686 address limits. Kernel-owned memory measures about 3.2 MiB on BIOS x86-64, BIOS i686, and UEFI. UEFI testing used 64 MiB because this OVMF setup produced no kernel serial output at 32 MiB; its roughly 44 MiB of boot-services memory was reclaimed after handoff and is reported separately. Physical-machine testing remains open. See [the audit](implementation/milestone-audit.md) for details.

## Build

Requirements and first-run setup are in the [Windows setup notes](implementation/milestone-audit.md#windows-setup). The repo pins the GNU-host Rust toolchain, plus a dated nightly for the custom i686 target. Python 3 runs the image builders and regression fixtures. QEMU and OVMF are needed for BIOS/UEFI emulation.

```powershell
.\scripts\build.ps1
```

The script builds both release artifacts and prints their sizes. To boot the current UEFI application, set `AUNIVRA_OVMF_CODE` to an OVMF code firmware image, then run:

```powershell
.\scripts\run-uefi.ps1
```

Expected serial markers include `AUNIVRA: LOADER_START`, `AUNIVRA: GOP_READY`, `AUNIVRA: KERNEL_FILE_OK`, `AUNIVRA: EXIT_BOOT_SERVICES`, `AUNIVRA: KERNEL_ENTRY`, `AUNIVRA: BOOT_INFO_OK`, `AUNIVRA: FRAMEBUFFER_READY`, `AUNIVRA: IDENTITY_MAP_REMOVED`, `AUNIVRA: KEYBOARD_READY`, and `AUNIVRA: GUI_READY`. The kernel reports availability for each PS/2 device and continues booting if either is absent. Mouse events appear on serial as `AUNIVRA: POINTER dx=-7 dy=-4 buttons=1`. Keyboard data errors and queue overflow have separate diagnostics, and input resumes after either condition.

After device initialization, x86-64 BIOS and UEFI builds load `AUNIVRA/INIT.ELF` from the boot volume and run the sample user process. It prints `AUNIVRA: USER_HELLO` through syscall `0x80`, exits, and reports `AUNIVRA: USER_MEMORY_RECLAIMED`. x86-64 can use the discovered AHCI controller or primary-master ATA PIO; i686 uses primary-master ATA PIO and does not start a user process.

At the kernel prompt, run `run aunivra/shell.elf` to start the separate user-mode shell. It supports `help`, `pwd`, `ls`, `cd`, `cat`, `run`, `echo`, `clear`, `version` and `exit`. `run <program>` returns to the user shell after the child exits, faults or receives Ctrl+C; `exit` returns to the kernel prompt. The hybrid image builder compiles and packages `AUNIVRA/SHELL.ELF`.

To exercise the kernel panic path, run `.\scripts\build.ps1 -TestPanic` and then `.\scripts\run-uefi.ps1 -Headless`. The QEMU command includes `isa-debug-exit`; the panic message is written to COM1 before exit.

## BIOS boot

Build and boot the current BIOS disk image in a visible SeaBIOS VM:

```powershell
.\scripts\build-bios.ps1
.\scripts\run-bios.ps1
```

The VM writes serial output to `build/bios-serial.log`. A headless run is available with `.\scripts\run-bios.ps1 -Headless`.

The BIOS runner defaults to the 64-bit `max` CPU model. To exercise CPUID selection and the i686 kernel on a Pentium II model, run `.\scripts\run-bios.ps1 -Cpu pentium2`.
BIOS diagnostics use stable `B001`–`B007` runtime codes; the image packer uses `B100` for input I/O and `B101` for invalid image layout.

## Hybrid BIOS/UEFI disk

Build one disk image and boot it through either firmware path:

```powershell
.\scripts\build-hybrid.ps1
.\scripts\run-hybrid.ps1 -Firmware bios -MemoryMb 32
.\scripts\run-hybrid.ps1 -Firmware bios -Cpu pentium2 -MemoryMb 32
.\scripts\run-hybrid.ps1 -Firmware uefi -OvmfCode $env:AUNIVRA_OVMF_CODE
```

The UEFI path loads from the FAT16 EFI System Partition. The image targets disk and USB boot; it is not an optical El Torito ISO.

The interactive shell and user input ABI checks run against QEMU. Build the standard image before checking the shell; the input-syscall check restores it when complete.

```powershell
.\scripts\build-hybrid.ps1
python scripts/check-shell.py
python scripts/check-input-syscall.py
```
