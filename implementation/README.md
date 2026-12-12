# Aunivra

> This design record covers the larger BIOS and UEFI systems. The default build now targets a 128 KiB text-only machine. See the [current build instructions](../README.md) and [memory map](kernel-feature-roadmap.md).

A small x86 operating system written in Rust, built for learning OS internals and optimization.

## Name and belief

AUNIVRA
The freedom to create

Computing is the extension of human freedom, not a limit. 

An operating system built on the philosophy of personal computing sovereignty.

The principle of **Unrestricted Creation**

A computer should belong to its owner. Entirely.

We believe technology exists to serve humanity, not to dictate its limitations.

The freedom to create, the freedom to explore, the freedom to understand, and the freedom to own should never be privileges granted by software.

We believe even the smallest machine deserves purpose. That computing power should not be wasted, that complexity should have a reason to exist, and that progress should not require abandoning perfectly capable hardware.

We do not believe that more software means a better experience. We believe that every byte, every instruction, and every process should earn its place.

Our ambition is not to build an operating system that does everything for everyone. It is to build a foundation that allows anyone to make something of their own.

An operating system should never become more important than the person using it.

Aunivra exists to give the machine back to its owner.

Made to be yours.

## Principles

1. **Sovereignty:** the owner controls the machine. Nothing runs, phones home or updates without their say.
2. **Efficiency:** every byte, instruction and process must earn its place. When in doubt, leave it out.
3. **Modularity:** features and drivers are optional at compile time (Cargo features). A build contains only what that machine needs.
4. **Transparency:** every design decision, unsafe block and memory region is documented and explainable.
5. **Freedom to create:** the system is a foundation others can build on, not a finished product that boxes them in.
6. **Unrestricted:** no artificial locks. No mandatory signing, no hidden modes, no hardware deliberately left behind.

## Vision

- **As light as possible.** The whole system boots and runs within **32 MB of RAM**, even on machines that have far more. Treat this as a hard budget, not a hardware requirement.
- **Looks good.** A clean graphical framebuffer console with a proper bitmap font and consistent colours. It should not look like a raw text dump, while staying within the memory budget.
- **Runs on PCs from 2001 to 2026.** One codebase covers 32-bit BIOS machines from the early 2000s through modern UEFI-only machines.
- **Fast because it does little.** No background services, no unnecessary drivers, short code paths.

## Hardware target (2001–2026)

Covering this range needs two CPU architectures and two firmware types:

| Era | CPU | Firmware | Covered by |
|---|---|---|---|
| 2001–~2010 | 32-bit only (Pentium III/4, Athlon XP, Pentium M, Core Duo, Atom N270/N280 netbooks) | Legacy BIOS | i686 kernel + BIOS loader |
| ~2004–~2011 | 64-bit (Athlon 64, Pentium 4 EM64T, Core 2) | Legacy BIOS | x86-64 kernel + BIOS loader |
| ~2012–~2019 | 64-bit | UEFI (usually with legacy CSM) | x86-64 kernel + UEFI loader |
| ~2020–2026 | 64-bit | UEFI only, no CSM | x86-64 kernel + UEFI loader |

The 32-bit and 64-bit eras overlap. 32-bit-only machines were sold in large numbers until about 2010, so the i686 kernel matters well beyond 2004.

### Baseline CPU features

**i686 (32-bit):**

- Assume only i686 (P6) instructions.
- Do not require SSE. The Athlon "Thunderbird" (sold in 2001) has none.
- Do not require PAE. Some early Pentium M parts do not advertise it. Use classic 32-bit two-level paging.
- Detect anything newer at runtime with `CPUID`.

**x86-64:**

- Assume baseline x86-64 only (x86-64-v1: SSE2, no SSE3+, no `CMPXCHG16B`).
- Never build with `target-cpu=native` or `x86-64-v2`, since early Athlon 64s lack instructions those assume.
- Detect other features at runtime.

**Both:**

- The kernel uses no floating point or SIMD (soft-float target, red zone disabled).

### Platform detection: prefer modern, fall back to legacy, assume neither

| Function | Modern path (needed on 2020+ machines) | Legacy fallback (2001-era machines) |
|---|---|---|
| Interrupt controller | Local APIC + IOAPIC, found via ACPI MADT | 8259 PIC |
| Timer | HPET / APIC timer / TSC | PIT |
| Keyboard | USB (xHCI) | PS/2 (8042; may be absent on modern machines, check ACPI FADT) |
| Platform tables | ACPI | Boot without ACPI if it is missing |
| Diagnostics | Screen (many modern laptops have no serial port) | Serial COM1 + screen |

Never assume either path exists.

### Devices across the range (later milestones)

| Device | 2001 hardware | Modern hardware |
|---|---|---|
| Input | PS/2, USB 1.1 (UHCI/OHCI) | USB (xHCI) |
| Storage | IDE/PATA | AHCI (SATA), NVMe |
| Display | VGA text, VESA VBE 2.0/3.0 | UEFI GOP framebuffer |

### Boot media

- **Older BIOS machines:** many 2001-era BIOSes cannot boot from USB reliably. The BIOS image must boot from CD-ROM (El Torito) and from hard disk (MBR).
- **Newer machines:** they boot from USB.
- **Goal:** a single hybrid ISO that boots on BIOS and UEFI, from CD or USB.
- **File names:** use short, upper-case 8.3 names on the boot volume (e.g. `\AUNIVRA\KERNEL64.ELF`). They work on FAT, ISO 9660 and old firmware alike.

## Architecture

### Boot-agnostic kernel

- The kernel never talks to firmware.
- Every loader (UEFI or BIOS) produces the **same handoff structure**:
  - memory map, using Aunivra's own region types
  - kernel physical/virtual location
  - stack
  - framebuffer info
  - optional ACPI RSDP
- The structure carries a magic number and version.
- The kernel only reads this structure.
- This is the key design rule that keeps multiple loaders and architectures manageable.

### Handoff structure rules

- **Identical layout on 32-bit and 64-bit.**
  - `#[repr(C)]` throughout.
  - Only fixed-width fields (`u32`/`u64`).
  - No `usize` and no raw pointers. Addresses are `u64` physical or virtual addresses.
- **Aunivra memory types:** the memory map uses Aunivra's own types, for example:
  - `Usable`
  - `Reserved`
  - `AcpiReclaimable`
  - `AcpiNvs`
  - `KernelImage`
  - `KernelStack`
  - `BootInfo`
  - `LoaderReclaimable`
  - `Framebuffer`
  - `BadMemory`
- **Translation:** each loader translates its firmware's map into these types: UEFI memory descriptors, or the BIOS E820 map. The kernel never sees firmware-specific types.
- **Reclaimable loader memory:** loader code and data are marked `LoaderReclaimable`. After boot the kernel can reuse them, so loader size costs no runtime RAM.

### Workspace layout

- Cargo workspace with separate crates:
  - **UEFI loader** (x86-64; later, possibly i686 UEFI for rare 32-bit UEFI tablets/netbooks)
  - **BIOS loader**
  - **Shared `no_std` kernel crate**: architecture-specific code is isolated under `arch/x86_64` and `arch/i686`.
- The handoff structure lives in a small shared crate used by all loaders and the kernel.
- Drivers and optional subsystems are Cargo features, off unless needed.

### Kernel selection

- **UEFI loader (x86-64):** always loads `KERNEL64.ELF`.
- **BIOS loader:** detects long-mode support with `CPUID` and picks a kernel:

| CPU | Kernel | Mode switches |
|---|---|---|
| 64-bit capable | `\AUNIVRA\KERNEL64.ELF` | real → protected → long mode |
| 32-bit only | `\AUNIVRA\KERNEL32.ELF` | real → protected mode, then stop |

- If the required kernel is missing, the loader prints a clear error naming the file and the detected CPU mode.

### Graphics within the memory budget

- **Framebuffer sources:**
  - UEFI: GOP framebuffer
  - BIOS: VESA VBE
  - Fallback: VGA text mode (80×25) when neither is available
- **Font:** a fixed bitmap font (e.g. 8×16 PSF) embedded in the kernel. No font rendering engine.
- **Memory cost:** the visible framebuffer lives in video memory (or firmware-reserved memory) and does not come out of the 32 MB budget. Only the back buffer does: **about 3 MB** at 1024×768×32-bit.
- **Rules:**
  - Default to 1024×768 (or the closest supported mode).
  - Use one back buffer in RAM.
  - **Never read from the framebuffer.** Video memory reads are extremely slow, especially on old hardware.
  - Copy only changed regions (dirty rectangles) from the back buffer to the framebuffer.
  - Map the framebuffer write-combining (PAT where available, otherwise MTRR). Without it, screen updates are slow on old machines.
  - Handle 16-, 24- and 32-bit pixel formats, since older VBE cards vary.

## Roadmap

Milestones 0–11 are complete for the scope recorded in [the milestone audit](milestone-audit.md). “Complete” denotes delivery and QEMU verification of each milestone's core objective; it does not imply physical-machine coverage or completion of deferred features listed below.

0. **Milestone 0: repository foundation — complete.** Pinned toolchains, workspace, linker/target configuration, Windows scripts and size reporting are documented and available.
1. **Milestone 1: x86-64 UEFI boot — complete.**
   - Own Rust UEFI loader boots the x86-64 kernel in QEMU (OVMF).
   - Prints diagnostics and the memory map over serial, then enters the kernel idle loop predictably.
2. **Milestone 2: Legacy BIOS loader — complete.**
   - Boots the same x86-64 kernel through the same handoff structure, in QEMU with SeaBIOS at `-m 32M`.
   - Includes `CPUID`-based kernel selection.
   - This checks boot viability at 32 MiB; it does not by itself verify the resident memory budget.
3. **Milestone 3: i686 kernel — complete.**
   - The BIOS loader boots `KERNEL32.ELF` on 32-bit-only CPUs.
   - This brings 2001–~2010 32-bit machines into range.
   - Requires nightly Rust (`build-std`) for the custom target.
4. **Milestone 4: Initial framebuffer console — complete.**
   - UEFI GOP and BIOS VBE select a supported direct framebuffer mode.
   - The kernel validates framebuffer bounds and prints to a scrolling text console using an embedded 8x16 bitmap font.
   - Diagnostics remain available over serial.
5. **Milestone 5: Hybrid BIOS/UEFI disk image — complete.**
   - One MBR raw disk image under 16 MiB boots through either legacy BIOS or UEFI from a disk or USB device.
   - BIOS boot code and fixed-LBA kernels remain below the EFI System Partition; UEFI uses a FAT16 MBR EFI partition and the standard `EFI/BOOT/BOOTX64.EFI` fallback path.
   - Optical El Torito ISO boot is a separate future format.
6. **Milestone 6: Handoff memory accounting — complete.**
   - Report the page-rounded kernel image, kernel stack, active page tables,
     boot-info page, memory-map backing allocation, and loader-reclaimable map
     ranges at kernel entry.
   - Keep firmware-reserved memory and framebuffer apertures separate from
     Aunivra-owned RAM. Do not treat configured QEMU RAM as a measurement of
     resident use.
   - This milestone accounts for handoff allocations; it does not claim a
     steady-state footprint until an allocator returns reclaimable pages.
7. **Milestone 7: Physical page allocation — complete for allocator and
   steady-state memory ownership in QEMU.**
   - Return only validated usable pages and return BootInfo/loader-only ranges
     only after their last kernel mapping and reference are removed.
   - Validate overflow, alignment, overlap, exhaustion, range capacity and
     i686 physical addressability; the 32 MiB steady-state Aunivra-owned budget
     passes on both BIOS CPU paths and UEFI.
8. **Milestone 8: Exceptions, interrupts, and timer.**
   - Install an x86 IDT with distinct exception diagnostics before enabling
     interrupts.
   - Add a periodic timer and route external interrupts through the detected
     controller: ACPI MADT Local APIC/IOAPIC when available, with the 8259 PIC
     fallback.
   - Keep interrupt handlers bounded; defer work to the kernel main loop.
9. **Milestone 9: Input devices and event delivery.**
   - Complete the in-progress PS/2 keyboard path, including key release,
     modifier, and error handling.
   - Bring up the first keyboard path by bounded polling before adding queued
     event delivery or mouse support.
   - Add PS/2 mouse support where firmware and hardware expose it; report an
     unavailable device without blocking boot.
   - Deliver keyboard and pointer events to a polling main loop through a
     bounded queue with an explicit overflow path.
10. **Milestone 10: Framebuffer graphics.**
    - Extend the existing console renderer with bounded pixel, rectangle, and
      bitmap drawing operations that handle each supported pixel format.
    - Add one back buffer and bounded dirty-region copies; include its RAM in
      the memory budget. Never read from framebuffer memory.
    - Verify drawing and scrolling under BIOS VBE and UEFI GOP.
11. **Milestone 11: User processes and files — complete for the x86-64 QEMU
    BIOS/UEFI scope.** The kernel loads one validated `AUNIVRA/INIT.ELF`, runs
    it in an isolated ring-3 address space, handles bounded write and exit
    syscalls, and reclaims its pages after exit or a user fault. x86-64 reads
    FAT16/FAT32 through AHCI DMA when available, with primary-master ATA PIO
    fallback; i686 uses ATA PIO. UEFI stages the regular launch file through
    firmware before ExitBootServices and passes a bounded copy in BootInfo. The
    ABI, ELF policy, limits and evidence are recorded in
    [`milestone-11-readiness.md`](milestone-11-readiness.md). i686 continues to
    boot the kernel without launching a user process.
12. **Milestone 12: First graphical shell — in progress.** The kernel command
    shell, movable graphical window, pointer-driven Help/Clear/minimize/restore
    controls, app launch path, AHCI runtime reads, user input-event syscall and
    a separately launchable x86-64 user shell with bounded filesystem syscalls
    are implemented and QEMU-checked. One child-app launch/resume path is also
    covered; recursive launches and physical-machine validation remain open; see
    [`milestone-12-graphical-shell.md`](milestone-12-graphical-shell.md).
13. **Later:**
    - USB keyboard and mouse, storage drivers beyond the boot device, and
      broader real-hardware testing across the supported era range.

## Milestone 1 details

### Design

- The UEFI loader:
  1. loads `\AUNIVRA\KERNEL64.ELF` from the boot volume
  2. validates it (see below)
  3. allocates the kernel stack and boot info
  4. builds page tables:
     - the kernel mapped in the upper half of the address space
     - an identity map of the loader's switch code, so it keeps running when the new page tables take effect
  5. obtains the memory map and translates it into Aunivra memory types
  6. exits boot services; no UEFI output is possible after this, so every check happens before it
  7. switches page tables and jumps to the kernel entry with the handoff structure
- The kernel uses its own entry point and stack, reports boot and memory-map diagnostics over serial, and halts. Panics produce diagnostics.
- Use Rust throughout, allowing minimal architecture-specific assembly where required.
- Supply:
  - reproducible Windows build and QEMU run instructions
  - artifact-size measurements
  - explanations of the boot sequence, memory ownership, unsafe code and design decisions

### Decisions

- **Kernel format:** ELF64, static, non-relocatable, linked for an upper-half address.
- **Kernel stack:** 32 KB, with an unmapped guard page below it so stack overflow faults instead of corrupting memory.
- **Dependencies:**
  - **Loader:** the `uefi` crate is allowed. Loader memory is reclaimed after boot, so it costs no runtime RAM. Still measure its binary size.
  - **Kernel:** no external crates.
- **Halt behaviour:**
  - **Test builds:** exit QEMU through `isa-debug-exit` with defined exit codes (success, panic, failure), so checks can be automated.
  - **Normal builds:** `cli; hlt` loop.
- **Release profile:** `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`.

### Invalid kernel cases

The loader must reject each of these with a distinct, clear error before exiting boot services:

- file missing
- file empty or truncated (shorter than its headers or segments claim)
- bad ELF magic
- wrong class (not ELF64) or wrong machine (not x86-64)
- wrong type (not an executable)
- no loadable segments
- segments overlapping each other or outside the allowed kernel address range
- entry point outside every loaded segment
- kernel larger than the size budget

### Serial output format

COM1 at `0x3F8`, 115200 baud, 8N1. QEMU runs with `-serial stdio`. Every line starts with `AUNIVRA:` so tests can match it:

```
AUNIVRA: LOADER_START
AUNIVRA: KERNEL_ENTRY
AUNIVRA: MMAP base=0x0000000000100000 len=0x0000000001F00000 type=Usable
AUNIVRA: MMAP_TOTAL usable=0x... reserved=0x... kernel_image=0x... kernel_stack=0x... page_tables=0x... boot_info=0x... memory_map=0x... loader_reclaimable_classified=0x... owned_tracked=0x...
AUNIVRA: KEYBOARD_READY
AUNIVRA: KEYBOARD_UNAVAILABLE
AUNIVRA: KEYBOARD_CONTROLLER_LOST
AUNIVRA: KEYBOARD_DATA_ERROR
AUNIVRA: KEYBOARD_QUEUE_OVERFLOW
AUNIVRA: MOUSE_READY
AUNIVRA: MOUSE_UNAVAILABLE
AUNIVRA: MOUSE_DATA_ERROR
AUNIVRA: MOUSE_QUEUE_OVERFLOW
AUNIVRA: POINTER dx=-7 dy=-4 buttons=1
AUNIVRA: TIMER_TICK
AUNIVRA: TIMER_ALIVE
AUNIVRA: IDLE
AUNIVRA: PANIC msg="<message>" at <file>:<line>
AUNIVRA: LOADER_ERROR code=<name> detail="<text>"
```

### Acceptance checks

- Build from a clean checkout and boot in QEMU.
- Serial output contains `AUNIVRA: KERNEL_ENTRY`, the memory map, and the expected idle or timer state. The kernel's idle loop uses `hlt`; there is no `HALT` success marker.
- A deliberate kernel panic, built with a `test-panic` Cargo feature, prints `AUNIVRA: PANIC` and exits QEMU with the panic exit code.
- Every invalid kernel case above prints `AUNIVRA: LOADER_ERROR` with its own error code.
- Size budgets are met and recorded.

### Boundaries

- Target x86-64 UEFI in QEMU for this milestone.
- Firmware and development tools may be external dependencies.

## Budgets and performance targets

### Size and memory

| Budget | Target |
|---|---|
| RAM (whole running system) | ≤ 32 MB |
| Kernel binary | < 1 MB |
| Loader binary | < 256 KB |
| Boot image | < 16 MB |

Track every size on every milestone. Size growth must be deliberate and explained.

### Timing

- **Timer:** measured with the CPU timestamp counter (TSC).
- **Start point:** `LOADER_START`. Firmware POST is excluded, since it takes several seconds on 2001-era hardware and is outside our control.
- **Environment:** record the QEMU acceleration mode used (TCG or WHPX) with every measurement.

| Interval | Target |
|---|---|
| Loader start → kernel entry | < 1 second |
| Kernel entry → first serial line | < 1 second |
| Kernel entry → memory map fully printed | < 1 second |
| Panic → diagnostic printed | < 1 second |

## Assembly policy

- **UEFI loader and kernel:** minimal assembly, only where Rust cannot express it (entry stubs, port I/O, control registers, interrupt stubs).
- **BIOS loader:** relaxed. It needs:
  - a 512-byte boot sector
  - 16-bit real-mode code
  - mode switches: real → protected → long mode for 64-bit kernels, or stopping at protected mode for 32-bit kernels
  - the A20 line enabled

  Every assembly block must be documented.

## Tech stack

- **Language:** Rust
- **Toolchain:**
  - Stable Rust GNU host, pinned in `rust-toolchain`. Both milestone 1 targets ship prebuilt on stable.
  - Nightly is introduced only at milestone 3, for `build-std`.
- **Rust build targets:**
  - `x86_64-unknown-uefi` (UEFI loader)
  - `x86_64-unknown-none` (64-bit kernel)
  - custom i686 soft-float target (32-bit kernel, milestone 3)
  - BIOS loader: 16-bit boot code as `global_asm!` with `.code16`, plus a custom target for the 32-bit stage (milestone 2)
- **Firmware:** UEFI and legacy BIOS
- **Emulator:** QEMU, with OVMF for UEFI and SeaBIOS for BIOS
- **Development host:** Windows

## Open questions

- **OVMF and SeaBIOS:** which exact versions, and are they vendored in the repo or downloaded by a script?
- **Console style:** see the Style section.

## Style

To be decided: a reference look ("similar to …"), then palette, font and layout. Must fit the graphics rules above (bitmap font, no font engine, single back buffer).

## Implementation plan and decision record

This section turns the vision into staged work. Decisions below are defaults for the first implementation; revisit a decision only when a milestone exposes a concrete constraint. Keep the project bootable at each milestone and record deviations here.

### Project scope and delivery order

The initial product is a small, single-core, x86 operating-system kernel that boots, reports its environment, and halts reliably. Multiprocessing, user processes, filesystems, networking, power management, and broad hardware support are not prerequisites for the first bootable system.

Build in this order:

1. Repository and reproducible build foundation.
2. x86-64 UEFI loader and minimal kernel boot in QEMU.
3. Memory ownership, validation, diagnostics, panic path, and negative cases.
4. BIOS boot path for x86-64.
5. i686 kernel and BIOS path.
6. Framebuffer console and boot media.
7. Input, timers, interrupts, storage, processes, and filesystem as separately scoped features.
8. Real-machine validation across a documented hardware matrix.

Each milestone must leave earlier boot paths working. Keep architecture-specific code behind small interfaces; do not build abstractions for later drivers before at least one concrete use requires them.

### Milestone 0: repository foundation

**Deliverables**

- Cargo workspace with `boot-protocol`, `kernel`, and `loader-uefi` crates; later add `loader-bios` and tools without changing the shared protocol casually.
- Pinned stable Rust toolchain for the first milestone, checked-in target/linker configuration, and one documented Windows build/run entry point.
- QEMU launch script, serial capture, and a short contributor guide explaining the host prerequisites and artifact locations.
- No third-party kernel dependencies. Keep the UEFI crate dependency confined to the loader.

**Exit criteria**

- A clean checkout can build the loader and kernel using documented commands.
- The generated artifacts and their byte sizes are reported by the build script.
- QEMU invocation is deterministic and preserves its exit code and serial output.

### Milestone 1: UEFI x86-64 contract

#### Kernel image and address layout

- Kernel is a static ELF64 `ET_EXEC`, machine `EM_X86_64`, with no dynamic linker, relocations, or runtime symbol resolution.
- Link the image at a documented canonical upper-half virtual base. Load its `PT_LOAD` segments into a contiguous, page-aligned physical allocation selected by the loader; honor each segment's virtual address, permissions, file size, and memory size. Zero the `p_memsz - p_filesz` tail. Reject arithmetic overflow, malformed alignment, overlapping virtual or physical ranges, unsupported flags, and any segment outside the configured kernel virtual window.
- The loader owns all ELF parsing and loading. The kernel receives the final segment ranges and does not parse its own ELF file.
- Keep the steady-state mapping deliberately small: kernel segments, kernel stack, boot-info object, memory-map array, and transition code. The first UEFI prototype temporarily identity-maps the first 4 GiB during post-exit bookkeeping, then removes that low mapping after the kernel consumes boot info. Do not promise a general physical direct map in Milestone 1.
- Use 4 KiB pages initially. Leave the stack guard page unmapped. Set writable/executable permissions from segment flags where practical; never map the kernel writable and executable at once.

#### Entry ABI

Define a project-specific, versioned entry ABI rather than relying on an implicit Rust function ABI:

- Entry symbol is a naked/assembly shim, not a Rust `extern "C"` function called with unspecified registers.
- On entry, paging is enabled, the loader's final page tables are active, interrupts are disabled, and the CPU is in 64-bit mode. The stack is 16-byte aligned before the jump; the shim establishes the documented Rust call alignment before calling Rust.
- `RDI` contains the canonical virtual address of the boot-info structure. No other general-purpose register carries an argument. The kernel must not return; returning enters a defined halt path.
- The loader clears direction flag and supplies a valid GDT. The kernel installs its own GDT before enabling interrupts in a later milestone. No UEFI boot-service calls are available after handoff.
- Boot-info address and all addresses inside it are fixed-width integers. Validate the magic, version, structure size, and array bounds before use.

#### Boot protocol and ownership

- Put the protocol definitions in the shared `no_std` crate. Use `#[repr(C)]`, fixed-width scalar fields, explicit reserved fields, and version/size fields. Do not expose Rust enums as ABI fields; use integer tags with documented values.
- Memory map entries contain physical base, byte length, and Aunivra type. Require page alignment for page-managed ranges; check base-plus-length overflow. Preserve unknown firmware ranges as `Reserved` rather than assuming they are free.
- Boot info contains the memory-map physical address and count, kernel virtual and physical ranges, stack range, framebuffer fields (zero/absent in Milestone 1 if unused), ACPI RSDP address if available, and loader reclaimable ranges. Document whether each address is physical or virtual in the field name and comments.
- Before handoff, all boot-info data and the memory map must be allocated from loader-owned pages, included in the final map, and mapped at the virtual addresses the kernel will read. Their ownership transfers to the kernel. The loader image and scratch allocations are marked `LoaderReclaimable` only if their pages are actually represented and no longer used after the jump.
- Normalize and coalesce adjacent map entries only when their Aunivra type and attributes match. Define deterministic precedence for overlapping firmware descriptors; reject impossible overlap instead of silently freeing memory.

#### UEFI exit and failure handling

- Complete file I/O, ELF validation/loading, page-table construction, serial setup, boot-info construction, and all diagnostics that need UEFI services before `ExitBootServices`.
- Obtain the memory map immediately before exit. If `ExitBootServices` returns a stale map key, reacquire the map and retry a bounded number of times without allocating or printing through boot services between map acquisition and retry. On exhaustion, stop with the best available pre-exit diagnostic.
- After a successful exit, use only the kernel's own mappings, serial port I/O, and loader-built data. No UEFI protocol or console calls.
- Every pre-exit failure reports a unique stable error code and human-readable detail over serial and firmware console when available. Every post-exit failure uses the minimal serial path and halts.

#### Milestone 1 acceptance

- Clean-checkout build and OVMF boot succeeds in QEMU; serial contains loader start, kernel entry, map summary, and the expected idle/timer state.
- Test-panic build emits the panic marker and produces the defined `isa-debug-exit` result.
- Each malformed/missing ELF fixture yields its own error code before `ExitBootServices`.
- Record loader/kernel sizes, peak boot allocations, and QEMU RAM/firmware configuration with the result.

#### Implementation status (2026-11-17)

- The UEFI loader and high-half x86-64 kernel boot in QEMU/OVMF with 128 MiB configured RAM and TCG acceleration.
- The loader builds four-level page tables, maps kernel text/rodata/data according to ELF permissions, and enables NX when CPUID reports support.
- A 32 KiB kernel stack is mapped above an unmapped guard page. A temporary low 4 GiB identity aperture supports post-exit loader bookkeeping; kernel image and stack pages are excluded from its identity aliases. The kernel reads boot info and removes the low PML4 mapping before entering its idle loop.
- Boot info contains a normalized/coalesced UEFI memory map. Low 1 MiB is reserved; kernel image, stack, and boot metadata receive Aunivra types. QEMU output includes `MMAP_TOTAL`, `IDENTITY_MAP_REMOVED`, and the kernel idle/timer state.
- A test-panic build emits `AUNIVRA: PANIC` and its message. QEMU terminates after the debug-exit write; its Windows process reports exit status 1, so the planned distinct numeric panic code still needs platform-specific verification.
- The invalid-image fixture runner passed 12 cases in QEMU: missing file, bad magic, wrong class, wrong machine, wrong type, no load segments, bad entry, overlapping segments, out-of-range segment, truncated segment, truncated header, and oversized kernel. Each produced its expected distinct loader error code. The 32 MB RAM budget has not been measured; the current UEFI QEMU baseline uses 128 MiB because OVMF boot was validated there.

### Memory budget definition

The 32 MB target applies to RAM made unavailable to other uses by Aunivra after handoff, including its kernel, stacks, page tables, boot metadata retained by the kernel, heap (once introduced), and RAM back buffers. It excludes firmware-owned memory, device memory/framebuffer aperture, and explicitly reclaimable loader pages after they are returned to the allocator. Report both (a) Aunivra-owned physical RAM at handoff and (b) steady-state usable memory consumed. Milestone 1 has no back buffer; later graphical milestones include the back buffer in the accounting. QEMU's configured RAM is a test environment value, not itself proof that the budget is met.

### Performance measurement policy

Treat the timing figures as goals, not correctness gates, until measurement is calibrated. Record QEMU version, acceleration mode, virtual CPU model, RAM size, firmware image/version, and command line. Use a monotonic timer when available; TSC measurements must record calibration method and whether the TSC is invariant. Do not compare TCG and hardware-accelerated results as if they were equivalent. Functional acceptance never depends on passing a wall-clock timing target on an uncalibrated host.

### Later milestone exit criteria

- **BIOS x86-64:** boots the same kernel/protocol through SeaBIOS, reports E820-derived map, handles missing/invalid image errors, and runs from a disk image. Keep real-mode and mode-switch assembly isolated and documented.
- **i686:** builds a separate 32-bit kernel with an explicitly documented custom target, classic two-level paging, and no SSE/PAE assumptions. The shared protocol remains layout-compatible; define truncation/rejection rules for addresses above 4 GiB. Prove with a 32-bit QEMU CPU model.
- **Graphics:** framebuffer metadata validates dimensions, pitch, pixel format, and address arithmetic; console supports supported pixel formats and VGA text fallback. Dirty-region copies are bounded and the back buffer appears in the memory budget.
- **Hybrid media:** one generated raw disk image boots via BIOS and UEFI; UEFI sees a FAT16 MBR EFI System Partition and the documented short uppercase paths. The current image targets disk/USB boot; CD/El Torito boot is not implemented.
- **Drivers and higher-level systems:** each driver or subsystem has a stated supported device set, feature flag, memory cost, failure behavior, and emulator or hardware acceptance case before implementation.

### Milestone 6 exit criteria

- `BootInfo` reports the active page-table allocation and the backing sizes of
  its own page and the memory map without changing the structure size.
- Kernel serial output reports the tracked owned handoff total and the
  classified `LoaderReclaimable` map total separately from usable and reserved
  memory.
- Map validation or arithmetic failures halt on a distinct diagnostic path.
- Record artifact sizes and QEMU firmware/RAM settings. Do not claim steady-state
  memory use until reclaimable pages are returned by a kernel allocator.

### Implementation status (2026-11-17, Milestone 2 BIOS bring-up)

- Added a BIOS boot sector and real-mode stage 2 in `crates/loader-bios/bios.S`. SeaBIOS loads the stage 2 and flat kernel from an IDE disk image, gathers E820 records, enables A20, enters protected mode and long mode, and transfers control using the same `BootInfo` ABI as UEFI.
- The BIOS path builds four-level page tables for the low identity aperture, high-half kernel, and guarded 32 KiB stack. The kernel boots with 32 MiB configured RAM in QEMU/SeaBIOS and prints `KERNEL_ENTRY`, `BOOT_INFO_OK`, the E820-derived map, `IDENTITY_MAP_REMOVED`, and `HALT`.
- `scripts/build-bios.ps1` builds and packs `build/aunivra-bios.img`; `scripts/run-bios.ps1` launches it. The image is a 1.44 MiB raw floppy-sized disk image presented as an IDE disk for the current QEMU test.
- The BIOS map now splits usable E820 ranges around page tables, the kernel image, and the kernel stack; low memory stays reserved. It sorts entries, rejects overlapping or overflowing ranges, and coalesces adjacent entries only when kind and attributes match. The kernel also checks map ordering and overlap before reporting it.
- BIOS runtime failures report stable serial codes: `B001` stage-2 read, `B002` missing E820 map, `B003` kernel read, `B004` map capacity, and `B005` map overlap or range overflow. The host packer reports `B100` input I/O errors and `B101` invalid ELF/layout. A short-disk fixture produced `B001`; an out-of-range kernel LBA produced `B003`.

### Implementation status (2026-11-17, Milestone 3 i686 bring-up)

- Added a pinned custom i686 target in `targets/i686-aunivra.json`, built with nightly `build-std` and `rust-src`. The target disables MMX/SSE/SSE2/AVX, uses the Pentium III instruction baseline, and does not enable PAE. The dedicated linker layout places the kernel at virtual `0xC0000000` and physical `0x00200000`.
- The BIOS stage 2 checks extended CPUID leaf `0x80000001` for long-mode support. It loads the x86-64 kernel when present and otherwise loads i686. Both paths pass the shared 152-byte `BootInfo` structure and E820-derived map.
- The i686 loader path builds a classic two-level page directory and page tables, maps the first 4 MiB identity window plus the high-half kernel and guarded 32 KiB stack, and does not touch CR4 or PAE. The kernel clears PDE 0 after consuming BootInfo.
- `scripts/build-bios.ps1` now builds both kernels into the BIOS disk image. `scripts/run-bios.ps1 -Cpu pentium2` exercises the 32-bit path; default `-Cpu max` exercises x86-64. Both configurations booted under QEMU with 32 MiB and produced `BOOT_INFO_OK`, `IDENTITY_MAP_REMOVED`, and `HALT`. QEMU `pentium2` confirms operation without SSE; this is emulator evidence, not physical-hardware validation.
- The i686 kernel keeps BootInfo and the memory-map array inside its 4 MiB identity window and rejects a map array or page-directory root outside that mapped range before casting to 32-bit pointers. E820 bases and lengths remain 64-bit, including ranges above 4 GiB; the current kernel does not allocate from those ranges.

### Implementation status (2026-11-17, Milestone 4 initial graphical console)

- The shared 152-byte `BootInfo` ABI now uses one former reserved slot for the framebuffer virtual base; its version and size remain unchanged. Supported pixel layouts are RGBX8888, BGRX8888, RGB888, and BGR888.
- UEFI discovers GOP, chooses the supported direct pixel format mode closest to 1024x768, maps the framebuffer into a dedicated high virtual range, and reports `GOP_READY`. BIOS selects VBE mode 0x118 (1024x768x24) when the firmware reports the expected direct-color linear mode; it maps the aperture into the x86-64 or i686 kernel address space.
- The kernel validates framebuffer base, dimensions, pitch, format, and buffer extent before volatile writes. It prints the Aunivra version, CPU architecture, framebuffer mode, and boot status using an embedded 8x16 code-page 437 font. It keeps a compact character grid in RAM and scrolls by redrawing from that grid after the kernel removes its low identity mapping.
- QEMU checks passed on UEFI OVMF, BIOS x86-64 (`-cpu max`), and BIOS i686 (`-cpu pentium2`), each with `FRAMEBUFFER_READY`, `IDENTITY_MAP_REMOVED`, and `HALT`. A visible BIOS VM showed the rendered console.
- This is the first terminal stage. It currently writes directly to framebuffer memory; there is no pixel back buffer, dirty-rectangle copy, write-combining setup, or VGA text fallback. Unsupported firmware modes continue through serial-only boot.

### Implementation status (2026-11-17, Milestone 5 hybrid disk image)

- Added `scripts/pack-hybrid.py`, which combines the existing BIOS MBR/stage 2 and fixed-LBA x86-64/i686 kernels with a 14 MiB FAT16 MBR EFI System Partition. The MBR partition begins at LBA 2048; BIOS loader sectors remain at LBAs 0, 1, 17, and 82. UEFI files are placed at `EFI/BOOT/BOOTX64.EFI` and `AUNIVRA/KERNEL64.ELF`.
- The BIOS boot sector now saves the BIOS drive number in low memory and leaves the standard MBR partition-table region available. `scripts/build-hybrid.ps1` builds all artifacts and emits `build/aunivra-hybrid.img`; `scripts/run-hybrid.ps1` selects BIOS or UEFI firmware for QEMU.
- The original 65 MiB image booted under SeaBIOS x86-64 (`max`, 32 MiB), SeaBIOS i686 (`pentium2`, 32 MiB), and OVMF UEFI (128 MiB). Each reached `FRAMEBUFFER_READY`, removed the temporary identity map, and halted normally. OVMF discovered the FAT16 EFI partition and loaded the fallback EFI application.
- This is a raw disk/USB image, not an optical ISO. No GPT backup table or El Torito boot catalog is included. The MBR EFI partition and FAT16 filesystem were verified by OVMF booting the loader and opening the kernel path.

### Historical implementation status (2026-11-17, Milestone 6 memory accounting)

This entry records the first implementation pass; its pending-QEMU note was
superseded by the boot handoff measurements dated 2026-11-18 below.

- `BootInfo` reuses its three reserved 64-bit slots for page-table bytes,
  boot-info page bytes, and memory-map backing capacity; its 152-byte layout is
  unchanged. The UEFI loader counts each active page-table allocation. The BIOS
  loader reports its fixed 64 KiB x86-64 or 28 KiB i686 page-table allocation.
- The kernel adds these allocations to the page-rounded kernel image and stack
  map entries and reports the result as `owned_tracked` in `MMAP_TOTAL`. It
  separately reports memory-map `LoaderReclaimable` bytes as
  `loader_reclaimable_classified`. These breakdown values overlap the aggregate
  reserved map total; framebuffer and firmware-reserved ranges are excluded from
  `owned_tracked`.
- The hybrid release build completed. Artifacts measured 37,592 bytes for the
  UEFI kernel, 38,400 bytes for the UEFI loader, 32,776 bytes for the BIOS
  x86-64 kernel, 32,768 bytes for the i686 kernel, 1,474,560 bytes for the BIOS
  disk, and 68,157,440 bytes for the hybrid disk.
- QEMU runtime confirmation is pending. BIOS loader scratch and stage-2 pages
  are not yet classified as reclaimable, and no allocator returns loader pages.
  This reports tracked handoff allocations only; it does not establish
  steady-state memory use or complete the 32 MiB budget acceptance.

### Implementation status (2026-11-17, hybrid image size)

- Reduced the FAT16 EFI System Partition from 64 MiB to 14 MiB. With its 1 MiB
  starting offset, the packed hybrid image is 15 MiB, below the 16 MiB image
  budget. The image was rebuilt; BIOS and UEFI boot verification after this
  resize is pending.

### Implementation status (2026-11-18, Milestone 9 keyboard events)

- The 8042 setup configures the first PS/2 port with bounded waits and requires
  the keyboard ACK. IRQ1 decodes Set 1 make/break bytes and queues key events
  with scan code, extended-key state, and press/release state. The decoder
  tracks Shift and Caps Lock for character translation. The 15-event ring
  reports queue overflow separately from controller parity or timeout errors.
- The kernel loop consumes queued events and echoes printable US-layout input;
  Enter and Backspace retain their console behavior. USB input, PS/2 mouse,
  ACPI FADT discovery, and keyboard LED updates remain deferred. Formatting,
  warning-free x86-64 clippy, and release image builds succeeded. The kernel
  artifacts are 26,176 bytes (x86-64 ELF) and 39,583 bytes (either BIOS flat
  payload). QEMU verification of event behavior remains pending.

### Implementation status (2026-11-18, Milestone 10 drawing primitives)

- The framebuffer screen now has bounded pixel writes, clipped rectangle fills,
  and 8x16 bitmap drawing. The console uses these operations for clearing and
  glyph rendering. All four existing RGB/BGR formats use the same validated
  pitch and volatile write path; framebuffer memory is never read.
- Rendering still writes directly to the framebuffer. The back buffer and
  dirty-region copies are pending: the BIOS loader currently transfers a
  kernel image through a 61,440-byte buffer, so placing a 3 MiB back buffer in
  the kernel image would exceed its supported transfer size. A handoff memory
  allocation strategy is needed before adding that buffer. Formatting,
  warning-free x86-64 clippy, and release builds for UEFI, BIOS x86-64, and
  BIOS i686 succeeded; the x86-64 ELF remains 26,176 bytes and each BIOS flat
  payload 39,583 bytes. QEMU graphics verification for this change is pending.

### Milestone 10 complete (2026-11-19)

- The kernel allocates a bounded 1024×768, 32-bit RGB back buffer as 768
  physical pages, maps the pages into a writable supervisor-only range before
  removing the identity map, and includes their 3 MiB in live ownership
  reporting. The page allocator tracks allocations so release rejects invalid
  and repeated frees.
- Public pixel, clipped rectangle and MSB-first monochrome bitmap operations
  draw into RAM. Rendering accumulates a bounded dirty rectangle and copies
  only that rectangle to the firmware framebuffer with volatile writes; the
  framebuffer is never read. The renderer supports RGBX8888, BGRX8888, RGB888
  and BGR888 and validates pitch, size and clipping bounds.
- `scripts/build-hybrid.ps1 -TestGraphics` builds a visual fixture.
  `python scripts/check-graphics.py` verifies its exact pixel colors, bitmap
  bit order, short-input rejection and right/bottom clipping from QEMU
  screenshots. It also verifies console drawing and scrolling on BIOS VBE
  x86-64, BIOS VBE i686 and UEFI GOP. The fixture checks all four software
  pixel encoders; QEMU presents BIOS in 24-bit and UEFI in 32-bit mode.
- The existing `graphics::print` path remains available for future syscall
  output. VGA text fallback, 16-bit VBE, write combining and physical hardware
  validation remain deferred.

### Boot handoff and console verification (2026-11-18)

Measured with the release profile and QEMU 11.1.3 under TCG. SeaBIOS ran on
pc with max and pentium2 at 32 MiB. OVMF ran on q35 at 128 MiB with the
QEMU package's edk2-x86_64-code.fd (SHA-256
33090cc07675baa5190d9f1e84bf5176b33bcbfa9bacac522961150cdb6dbb2a).
The baseline reached KEYBOARD_READY on all three paths.

| Release artifact | Before (bytes) | After (bytes) |
|---|---:|---:|
| x86-64 kernel ELF, used by UEFI | 37,592 | 26,112 |
| BIOS x86-64 flat payload | 32,776 | 39,577 |
| BIOS i686 flat payload | 36,864 | 39,577 |
| BIOS loader ELF | 8,488 | 8,640 |
| BIOS stage 2 on disk | 4,104 | 4,260 |
| UEFI loader PE | 38,400 | 36,352 |
| BIOS disk image | 1,474,560 | 1,474,560 |
| Hybrid disk image | 15,728,640 | 15,728,640 |

| QEMU path | Tracked handoff, before to after | Live pages after teardown | Reclaimed |
|---|---:|---:|---:|
| BIOS x86-64 | 148 to 152 KiB | 116 KiB (44 KiB page tables) | 0 |
| BIOS i686 | 112 to 116 KiB | 96 KiB (24 KiB page tables) | 0 |
| UEFI x86-64 | 168 to 172 KiB | 108 KiB (36 KiB page tables) | 0 |

The live subset covers the 40 KiB image, 32 KiB stack and reachable page
tables. The framebuffer aperture and firmware-reserved ranges are outside
these totals. IDT, GDT, console grid and keyboard queue are included in
the image. The 15,000-byte grid is in BSS and still consumes RAM. BIOS
flat packaging materializes the zero fill and its alignment padding.

The boot-info page, map backing and detached identity tables cease to be
used after teardown. In these runs, detached or unused table allocations
totaled 20 KiB for BIOS x86-64, 4 KiB for i686 and 28 KiB for UEFI. Boot
metadata totals 16 KiB in BIOS and 36 KiB in UEFI. BIOS stage 2, the E820
buffer and kernel read bounce buffer are also finished at handoff. Low BIOS
memory remains conservatively reserved, including firmware areas. UEFI
loader code, the final firmware descriptor buffer and the unmapped stack
guard allocation are candidates for reuse after their final access and
ownership checks. The physical allocator had no production caller and was
removed. No pages have been returned for reuse.

UEFI uses its 32 KiB handoff allocation for sorting, splitting and
coalescing. This removes a simultaneous 32,760-byte normalization vector
and its final copy. The separate UEFI-owned final descriptor buffer still
exists. The kernel input allocation is sized from file metadata and limited
to 1 MiB. It is freed before the final firmware memory map is acquired.
Above 4 GiB, the loader maps only the page containing the CR3 switch,
using two or three additional paging pages depending on address. The
measured OVMF boot used the existing low aperture. BIOS E820 scratch grew
from 1,536 to 1,560 bytes including one probe record. The BIOS disk read
bounce transfer grew from 33,280 to 39,936 bytes on x86-64 and from 36,864
to 39,936 bytes on i686. A full peak-RAM profile was not measured.

Build and run the regression images with:

    .\scripts\build-hybrid.ps1 -TestException
    .\scripts\build-bios.ps1 -TestE820 exact
    .\scripts\build-bios.ps1 -TestE820 overflow
    .\scripts\build-hybrid.ps1
    python scripts/check-boot.py
    .\scripts\check-invalid-elf.ps1

The exception image delivers deliberate #UD vector 6 after identity-map
removal on each path. The E820 fixtures exercise 64 legacy-size records
ending on carry and rejection of a valid 65th record with B004. The other
collector errors are B006 for a bad signature and B007 for an invalid
record length. The console test checks QEMU's halted state, repeated IRQ1
wakeups, blank cells, wrapping, backspace and repeated scrolling with
framebuffer captures. The idle race test uses a hardware breakpoint at STI
and injects a scancode through the emulated 8042 before resuming. The BIOS
x86-64 build reached the framebuffer prompt without COM1. Both BIOS paths
reached the serial prompt without VGA. Fresh negative disk fixtures
produced B001 and B003. The UEFI suite checks 12 missing, oversized and
malformed image cases.
Boot and exception logs are written under build/.

Hardware validation is pending. The IRQ path assumes a legacy PIC and
8042-compatible controller. ACPI-based controller discovery, IOAPIC
routing and USB input are deferred. Exception handlers use the current
kernel stack. Delivery with a broken stack requires a separate double-fault
stack. The QEMU runs did not place the EFI image above 4 GiB, inject
short UEFI reads or a stuck UART status, or exercise unaligned 32-bit
framebuffer metadata. The 32 MiB BIOS runs establish boot viability.

### Legacy timer and optional keyboard (2026-11-18)

The kernel initializes and masks the legacy 8259A PIC independently of PS/2.
PIT channel 0 runs at 100 Hz and IRQ0 increments the timer while the CPU is in
`sti; hlt`. Keyboard initialization only unmasks IRQ1 after the 8042 has been
configured. If the controller is absent, the kernel reports
`KEYBOARD_UNAVAILABLE`, enters `IDLE`, and continues to emit a timer heartbeat.

`python scripts/check-boot.py` passed the console tests on BIOS x86-64, BIOS
i686, and UEFI, including echo, editing, wrapping, scrolling, and the IRQ1 idle
race. A BIOS QEMU machine started with `i8042=off` reached idle and emitted
multiple timer heartbeats. BIOS without COM1, the E820 exact/overflow fixtures,
and invalid BIOS reads also passed. The kernel ELF is 26,176 bytes and the BIOS
flat payload is 39,591 bytes. Physical-machine validation is pending; the
legacy PIC/PIT path does not replace the planned ACPI APIC discovery.

### PS/2 scan-code verification (2026-11-19)

The Set 1 decoder in `crates/kernel/src/keyboard.rs` updates Shift and Caps
Lock only for unprefixed codes. Print Screen's extended fake Shift bytes
previously changed the case of subsequent letters.

    .\scripts\build-hybrid.ps1 -TestException
    .\scripts\build-bios.ps1 -TestE820 exact
    .\scripts\build-bios.ps1 -TestE820 overflow
    .\scripts\build-hybrid.ps1
    python scripts/check-boot.py

The boot suite passed on QEMU 11.1.3 with TCG, using SeaBIOS on pc with max
and pentium2 at 32 MiB and the OVMF image above on q35 at 128 MiB. The added
test injects translated Set 1 make and break bytes through the emulated
8042, checks that Print Screen leaves Shift state intact, and checks that
ordinary key releases produce no additional characters. The framebuffer
assertion for lowercase c failed on the previous BIOS x86-64 decoder and
passed on all three boot paths with the fix. The suite also covers the IRQ1
idle race, console scrolling, deliberate #UD, and a BIOS guest without an
8042. Serial logs and the scan-code screenshots are under `build/`.

The release x86-64 ELF measured 26,176 bytes, each BIOS flat payload 39,591
bytes, and the hybrid image 15,728,640 bytes. Tracked handoff memory was
152 KiB, 116 KiB, and 172 KiB on BIOS x86-64, BIOS i686, and UEFI,
respectively. Live image, stack and paging structures after teardown were
116 KiB, 96 KiB, and 108 KiB, with zero reclaimed bytes on each path.
Peak RAM was not measured.

### Milestone 9 PS/2 input verification (2026-11-19)

IRQ1 and IRQ12 share the 8042 data register. The controller's AUX status bit
selects the decoder for each byte. A standard three-byte mouse packet delivers
signed nine-bit X/Y movement (positive Y is up) and the current left, right and
middle button states. A hardware counter overflow suppresses movement on the
affected axis. The foreground loop reports pointer events on serial.

Both devices share a 15-event FIFO. When full, the driver keeps the queued
events, drops the incoming event and latches an overflow diagnostic for its
source. Keyboard parity, timeout and device overrun errors discard damaged
input and clear partial sequences and held modifiers. Each port is probed
with bounded waits.

Build the fixtures and run the regression suite from the repository root.

```powershell
.\scripts\build-hybrid.ps1 -TestInput
.\scripts\build-hybrid.ps1 -TestException
.\scripts\build-hybrid.ps1 -TestExceptionError
.\scripts\build-hybrid.ps1 -TestDoubleFault
.\scripts\build-hybrid.ps1 -TestUnexpectedIrq
.\scripts\build-bios.ps1 -TestE820 exact
.\scripts\build-bios.ps1 -TestE820 overflow
.\scripts\build-hybrid.ps1
python scripts/check-boot.py
```

The idle-edge test samples HLT and IP together, waits for the first glyph,
and stops at STI with IF clear. With periodic PIT wakeups disabled, an
injected IRQ1 must wake the guest and render the next glyph. The suite
also exercises Print Screen, Pause and malformed sequences, Shift and Caps
Lock, interleaved keyboard and mouse bytes, and QEMU mouse movement and
button transitions. The test-input image injects parity and timeout status
at the driver's byte-receive boundary and fills the FIFO before the first
foreground read. The checks compare all retained characters and exercise
both devices after overflow. The full boot suite passed on BIOS x86-64 and
i686 at 32 MiB and on UEFI x86-64 at 128 MiB in QEMU. Five additional
boots per target passed the idle-edge and pointer checks. USB, wheel
protocols, ACPI FADT presence checks and physical-machine validation remain
outside this verification.

### ACPI interrupt routing and double-fault verification (2026-11-19)

UEFI prefers the ACPI 2.0 configuration table GUID and falls back to the
ACPI 1.0 GUID. BIOS searches the EBDA and the BIOS ROM area. Both pass the
physical RSDP in the existing boot-info field. The kernel validates the
ACPI checksums, reads the MADT through a temporary high virtual page, and
clears that mapping before removing the low identity map.

The kernel then maps Local APIC and IOAPIC register pages uncached and
routes PIT IRQ0, PS/2 keyboard IRQ1, and PS/2 mouse IRQ12 to the boot CPU.
The routes honor MADT ISA interrupt source overrides, including polarity
and trigger mode. The IRQ handlers acknowledge the selected controller.
The legacy 8259 PIC is the fallback when the ACPI xAPIC route is unavailable.

On x86-64, the double-fault gate uses a dedicated IST stack. On i686 it
switches to a dedicated hardware task and stack. Exception diagnostics
include vector, error code, and instruction pointer.

    .\scripts\build-hybrid.ps1 -TestException
    .\scripts\build-hybrid.ps1 -TestExceptionError
    .\scripts\build-hybrid.ps1 -TestDoubleFault
    .\scripts\build-hybrid.ps1 -TestUnexpectedIrq
    .\scripts\build-hybrid.ps1 -TestInput
    .\scripts\build-bios.ps1 -TestE820 exact
    .\scripts\build-bios.ps1 -TestE820 overflow
    .\scripts\build-hybrid.ps1
    python scripts/check-boot.py

The QEMU suite covers APIC routing, repeated PIT heartbeats, and PS/2
delivery on BIOS x86-64, BIOS i686, and UEFI x86-64. After identity
teardown, it checks invalid-opcode, general-protection and stack-induced
double faults, plus fatal handling of an unassigned IRQ vector. The input
fixture invokes the spurious interrupt gates and checks that execution returns. The BIOS
tests with ACPI disabled also exercise PIC timer and input delivery. The
tested OVMF build stopped before kernel entry with ACPI disabled. The APIC
path currently targets xAPIC mode on the boot CPU. Physical hardware remains
unverified.

The release hybrid image was 15,728,640 bytes, with an x86-64 ELF of
41,888 bytes and BIOS payloads of 80,633 bytes (x86-64) and 76,505 bytes
(i686). BIOS stage 2 measured 4,420 bytes. Tracked handoff memory and
live image, stack and paging memory after teardown were 192 and 156 KiB
on BIOS x86-64, 152 and 132 KiB on BIOS i686, and 212 and 148 KiB on UEFI
x86-64. The UEFI run reclaimed 36 KiB of boot metadata. Both BIOS runs
reported zero reclaimed bytes.

### Milestone 11 implementation and dependency record

The dependency audit is closed for the first cooperative process. A scheduler,
preemption, writable filesystems and multiple processes remain out of scope.

1. **Milestone 8 interrupt safety — verified within the QEMU scope in the
   milestone audit.** It covers #UD/#GP frames, stack-induced #DF, ACPI xAPIC
   routing, timer acknowledgements, unexpected and spurious IRQs, and BIOS PIC
   fallback. Physical hardware and UEFI PIC fallback remain unverified. User
   exception frames and interrupted-register return are part of the later
   privilege-transition work.
2. **Milestone 9 event delivery — verified for standard PS/2 devices in QEMU.**
   The suite covers the bounded queue, overflow/error paths, and idle wakeup
   under injected press, release, extended and malformed sequences. Missing
   8042 hardware does not block boot. USB and physical-hardware coverage remain
   open; user mode does not depend on USB input.
3. **Complete kernel-owned physical memory.** The kernel now has an initial
   physical page allocator. **Closed for allocator correctness and
   steady-state ownership in the tested QEMU scope.** `scripts/check-allocator.py`
   exercises overflow, inward alignment, overlapping allocatable/reclaimable
   ranges, exhaustion, invalid/double frees, fragmentation, fixed-range
   capacity, loader/BootInfo reclamation, reserved-range exclusion and the
   i686 4 GiB limit on all three boot paths. It reports free, reclaimable,
   managed, handoff-owned and post-teardown-owned bytes. BootInfo and
   LoaderReclaimable ranges become free only after identity-map teardown.
   BIOS x86-64, BIOS i686 and UEFI steady-state Aunivra ownership measure
   3,334,144, 3,309,568 and 3,330,048 bytes, respectively. Handoff-owned
   bytes were 225,280, 184,320 and 245,760. BIOS QEMU used
   32 MiB; OVMF UEFI used 64 MiB because the 32 MiB OVMF attempt produced no
   kernel serial output. That UEFI map classified 46,305,280 bytes as
   LoaderReclaimable and returned 46,342,144 bytes including boot metadata
   after handoff. This temporary firmware/loader footprint is reported
   separately from Aunivra's retained ownership. Physical-machine validation
   and whether other firmware boots within 32 MiB remain unverified.
4. **Virtual-memory ownership — implemented and verified.** The x86-64
   process root shares only supervisor kernel mappings, tracks every owned
   mapping/page-table page for rollback and teardown, uses user permissions for
   process pages, and validates pointers before syscall reads. W^X ELF segments
   are enforced. When NX is unavailable, writable user data/stack cannot be
   made non-executable by hardware; kernel mappings remain supervisor-only.
   BIOS and UEFI QEMU tests cover isolation, read-only code, fault containment,
   cleanup and allocator reuse.
5. **Privilege transition and process contract — implemented and verified.**
   Ring-3 selectors, TSS `RSP0`, the return path and exception frames are in
   place. `rax=0` exits with status in `rdi`; `rax=1` writes `rsi` bytes from
   the user pointer in `rdi` (bounded to 1024 bytes); unknown calls return
   `u64::MAX`. User divide/page faults terminate and clean up the process;
   kernel faults remain fatal. One cooperative process only; no preemption.
6. **Milestone 10 console prerequisites — complete.** The kernel has an
   allocator-backed 3 MiB buffer, bounded drawing and dirty-region copies,
   serial memory accounting, and a console print path. QEMU coverage includes
   clipping, scrolling, all four supported software pixel layouts, BIOS VBE and
   UEFI GOP. The framebuffer write path contains no reads.
7. **Boot-file path and ELF validation — implemented and verified.** x86-64
   uses bounded AHCI DMA when available, falling back to ATA primary-master
   LBA28 PIO, with a read-only FAT16/FAT32 parser for the MBR partition of type
   `0xEF`; i686 uses ATA PIO. UEFI opens the launch path before ExitBootServices
   and supplies a bounded BootInfo copy. Both load only
   `AUNIVRA/INIT.ELF`, capped at 64 KiB. ELF64 ET_EXEC validation checks the
   class, endianness, machine, program-header bounds, load sizes, arithmetic,
   user address limits, alignment, overlap, permissions and executable entry.
   Disk reads run synchronously before interrupts are enabled.


### Decisions to defer until relevant

- Exact firmware image versions and whether development images are downloaded or locally supplied: settle in Milestone 0 and document hashes/URLs or expected paths.
- Back-buffer and write-combining strategy: settle before adding frequently updated console output.
- Allocator design: the physical page allocator's QEMU acceptance fixtures and
  ownership limits are recorded under Milestone 7. User address spaces and
  process teardown now use its tracked allocation and reclamation paths.
- Interrupt controller, timer, keyboard, and storage implementations: decide in their milestones based on the supported hardware matrix, keeping capability detection and fallback behavior explicit.
- Secure Boot support: out of scope for the initial milestones; decide separately before making any claim of UEFI Secure Boot compatibility.

### Plan review checklist

Before each milestone, review the decisions it depends on and update this file
with measured results and any change in scope. Milestone 11 dependencies,
verification and exclusions are recorded in
[`milestone-11-readiness.md`](milestone-11-readiness.md).
