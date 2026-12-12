# Aunivra 32 KiB Ancient-Hardware Plan

> Historical plan. The current RAM target is 128 KiB. The reset ROM now also boots the core in 32 KiB under QEMU. See the [current build instructions](../README.md) and [memory map](kernel-feature-roadmap.md).

Status: implementation in progress. The tiny BIOS path is a separate profile;
this plan does not replace the existing larger-memory runtime target.

## Objective

Build the smallest useful Aunivra kernel that boots and remains within a hard
**32 KiB (32,768-byte) physical-RAM budget** on the oldest supported target.
The limit covers the loader while it is active, loaded kernel code, writable
kernel state, stacks, interrupt or paging structures, device buffers, and
temporary boot data. A feature counts against the budget even if its memory is
used only during startup.

The low-memory build prioritizes dependable boot, a text console, keyboard
input, a timer, and a small command interpreter. Networking, audio, filesystems,
user programs, and graphics are later, separately budgeted features. The build
must not silently fall back to a larger memory configuration.

## Existing-state correction

The current project documents a 32 MiB whole-system budget and a 32 KiB kernel
stack. Its latest x86-64 BIOS build is about 203 KiB for the kernel ELF and
reports about 3.27 MiB of steady kernel-owned RAM. A 1024x768 back buffer alone
uses 3 MiB. The current x86-64 high-half paging, framebuffer, user-process,
filesystem and device-driver design is not a 32 KiB implementation. See the
[current vision](README.md), [shell milestone](milestone-12-graphical-shell.md)
and [memory audit](milestone-audit.md).

Keep the existing build usable while the low-memory profile is developed.
Do not claim that profile meets the target until its boot-time peak is measured
on the selected machine or an emulator with the same memory map.

### Work started against this plan

- A separate 32-bit BIOS loader and Rust kernel profile has been added under
  `crates/tiny-loader` and `crates/tiny-kernel`.
- The kernel has no paging, framebuffer buffer, allocator, filesystem, or user
  processes. It uses VGA text memory and polling PS/2 input. A fixed IDT,
  remapped PIC, 100 Hz PIT tick, fatal exception display and `uptime` command
  are implemented. An optional PC-speaker tone is behind the
  `audio-pc-speaker` feature.
- Optional `storage-ata-pio` and `network-ne2000` features now contain a
  read-only primary-master LBA28 PIO driver and a polling NE2000 raw Ethernet
  driver at ISA I/O base `0x300`. They are disabled in the default build. The
  NE2000 driver uses the NIC's receive ring and a single 1,518-byte caller
  buffer; the shell exposes `disk`, `readsector`, `net` and `netpoll` when the
  matching feature is enabled.
- The linker/packer low-memory window is now 24 KiB to make room for optional
  drivers. This leaves the 2 KiB stack and the loader's low-memory placement
  below 32 KiB, but does not establish the complete firmware/RAM budget.
- The first release build produces a 1,471-byte loadable kernel image and
  reserves a 2 KiB kernel stack. The BIOS disk image packages successfully.
- The latest source compiles through Rust code generation but has not linked:
  Windows Application Control blocks `rust-lld`. The attempted MSYS2 MinGW
  linker is PE-only and rejects the ELF target's linker arguments. The prior
  1,471-byte measurement predates the interrupt, timer and driver changes.
- The image reaches the prompt in QEMU when configured with 1 MiB RAM. With
  QEMU's standard PC firmware and only 32 KiB configured, the firmware does not
  reach the boot sector or initialize the display. This is an open platform
  blocker; a successful compile or a small kernel payload does not prove the
  total 32 KiB physical-RAM target.

Build the profile with `scripts/build-tiny.ps1`. Use
`scripts/run-tiny.ps1 -MemorySize 1M` for the current SeaBIOS boot path; the
default `32K` launch is retained as a failure-reproduction configuration until
the firmware/target mismatch is resolved.

## Target contract to lock first

The current documentation spans Pentium III-era BIOS through modern UEFI, but
those machines do not share a 32 KiB boot contract. Before choosing a loader or
CPU mode, record:

- Exact first target machine, processor, chipset and memory map.
- The hard cap is 32 KiB of total installed physical RAM. Report firmware-
  reserved RAM separately because it reduces the amount Aunivra can use.
- Firmware and boot medium: legacy BIOS, a monitor/ROM, or another mechanism.
- Whether the program image executes from ROM/flash or must be copied into RAM.
- Required console and input devices on that machine.
- Which optional features, if any, must fit into that same 32 KiB build.

For planning, start from the repository's oldest documented PC class: legacy
BIOS and 32-bit P6/i686-era x86, with no SSE or PAE requirement. Treat that as a
provisional CPU floor, not evidence that a particular board can boot with only
32 KiB installed. If the intended machine has an older processor, lower the CPU
floor before implementing the loader.

Use the oldest real machine as the baseline. Treat modern UEFI, 64-bit mode,
ACPI/APIC, USB, and SSE as optional until the baseline boots without them. If
the intended target is a PC-compatible legacy BIOS machine, prototype on the
oldest CPU and BIOS combination that Aunivra actually needs to support. Do not
assume that a generic QEMU `-m 32K` run accurately represents its firmware and
reserved-memory layout.

## Design rules for the low-memory profile

1. **One compile-time profile.** Add a distinct low-memory target/profile.
   Features are compiled out, not merely left unused at runtime. Keep the
   existing x86-64/UEFI-oriented build separate until the new profile is
   proven.
2. **No hidden allocation.** Use fixed-size static storage and explicit
   ownership. Avoid a general heap, unbounded queues, recursion, and large
   stack temporaries.
3. **Smallest CPU mode that meets the machine contract.** Prefer a simple
   single-CPU boot path. Do not build high-half mappings, four-level page
   tables, APIC routing, ACPI parsing, or user address spaces into the tiny
   profile unless its target requires them and the measured budget permits
   them.
4. **Text before graphics.** Use serial output or the target's text display.
   Do not allocate a pixel back buffer. A graphical framebuffer is a separate
   larger-memory profile.
5. **One job at a time.** Start with a single foreground kernel shell. Defer
   preemptive scheduling, multiple processes, and per-process stacks.
6. **Stream data.** Read or write one bounded block at a time. Do not cache
   whole files, images, or network transfers in RAM.
7. **Size-first builds.** Keep `no_std`, disable floating point/SIMD and unwind
   paths, optimize for size, strip symbols, inspect the linker map, and reject
   changes that exceed the image or RAM budget. Avoid general formatting and
   dependency code in the boot path.
8. **Hardware-specific drivers.** Include only drivers needed by the selected
   machine. Do not probe every modern bus at startup.

### Build and budget enforcement

- Give the tiny target its own Cargo feature set and linker script. Keep
  graphics, UEFI, ACPI/APIC, storage, networking, audio, and user-process
  modules out unless explicitly enabled for a larger profile.
- Keep the existing size-oriented release settings (`opt-level = "z"`, LTO,
  one codegen unit, `panic = "abort"`), and compile only `core` plus the
  minimum compiler builtins needed by the target. These settings reduce code;
  they do not replace removing unneeded subsystems.
- Avoid `format!`, general `core::fmt` paths, dynamic strings, floating point,
  large lookup tables, and heavyweight protocol or filesystem crates on the
  boot path. Prefer byte-oriented state machines and constant strings.
- Produce a linker map and section-size report for every build. Add linker or
  post-link assertions for loadable code, `.data`, `.bss`, stack and alignment
  limits. Include the loader's temporary overlap/peak in a separate boot-time
  check; ELF file size alone is not the RAM measurement.
- Use fixed-capacity arrays, one bounded console line, small event records,
  and streaming reads. Store immutable assets on boot media or ROM when the
  hardware supports it; never copy a whole file into RAM when it can be read
  in blocks.
- Measure stack high-water marks, queue high-water marks, allocator use (if
  any), and peak boot scratch. Keep a reserve instead of treating all 32 KiB
  as usable application space.

## Provisional RAM envelope

These are planning caps, not measured results. The final layout must be derived
from the selected hardware map and linker output. The sum must never exceed
32,768 bytes at any point during boot or operation.

| Live allocation category | Initial cap |
|---|---:|
| Firmware work area, loader, handoff and boot scratch at peak | 6 KiB |
| Resident kernel code and read-only data, if copied into RAM | 12 KiB |
| Writable kernel state and device state | 2 KiB |
| Kernel stack | 2 KiB |
| Console, keyboard and command buffers | 2 KiB |
| Interrupt tables, page tables, or equivalent platform state | 2 KiB |
| Uncommitted safety margin | 6 KiB |
| **Total** | **32 KiB** |

If the selected boot method requires larger firmware work areas or page tables,
reduce the feature set or revise the platform. Do not consume the safety margin
without updating and revalidating the entire budget. If executable code runs
from ROM, record that fact and still count every RAM copy and writable section.

## Implementation phases

### Phase 0 — Correct the target and baseline

- Resolve the target contract above and update the project's vision from 32 MiB
  to the explicitly chosen memory limits.
- Capture the existing image's section sizes, linker map, boot-time allocations,
  stack high-water mark, and steady-state ownership as a comparison point.
- Mark each current subsystem as **required for tiny**, **optional**, or
  **excluded from tiny**. Do not infer that a feature fits because its steady
  allocation is small; its code and boot-time peak also count.
- Write a target memory map showing firmware-reserved ranges, usable RAM, boot
  loader placement, kernel placement and device memory.

**Exit gate:** a reproducible boot configuration and a byte-level budget exist
before low-memory architecture work starts.

### Phase 1 — Create the minimal boot path

- Add a separate target and image builder for the baseline machine. Keep its
  entry and handoff as small as possible; copy only required boot parameters.
- Load only the tiny kernel image, or execute from ROM when the hardware
  supports that. Avoid loading a second architecture's kernel or UEFI payload.
- Use only the CPU mode needed by the selected target. Retain a boot failure
  path that reports through the simplest available serial or display output.
- Make the linker fail when resident code, static data, or load segments exceed
  their assigned caps.

**Exit gate:** cold boot reaches a fixed kernel entry and idle loop on the
target with measured peak RAM below 32 KiB.

### Phase 2 — Minimal kernel services

- Keep a small panic/fault path, bounded interrupt handling if required, one
  timer source, one keyboard path, and one text console.
- Prefer polling where interrupt setup costs more than it saves; if interrupts
  are used, use the platform's simplest supported controller and fixed-size
  state.
- Add a fixed-capacity line editor and a short built-in command table. Begin
  with `help`, `version`, `clear`, `mem`, and `reboot` only where supported.
- Use the smallest stack that passes worst-case call-depth checks. Avoid
  recursive parsers and stack-allocated file or packet buffers.

**Exit gate:** interactive boot and basic commands work while stack and memory
high-water marks stay inside the budget.

### Phase 3 — Stable memory and fault behavior

- Replace the current broad page allocator with the smallest memory mechanism
  the target actually needs: no allocator if a fixed layout suffices, otherwise
  a bounded arena or a tiny fixed-block allocator.
- Reserve memory explicitly for loader handoff, kernel, stack, display,
  firmware, and devices. Reject overlap and arithmetic overflow.
- Add linker-map and runtime accounting for both peak boot and steady state.
- Add stress checks for allocation exhaustion, repeated commands, malformed
  input, stack limits, and reboot/fault recovery.

**Exit gate:** every RAM region has an owner; exhaustion fails safely; no
scenario silently crosses 32 KiB.

### Phase 4 — Storage and file access, only if needed

- Select one storage device present on the baseline machine. Use firmware
  services during boot only if they exist and their memory cost is measured;
  otherwise add one minimal native driver.
- Start with one read-only, bounded format or a compact immutable image. Keep
  directory depth, file size, and transfer buffers capped.
- Add writes only after defining crash behavior, metadata validation, and the
  extra buffer cost. Do not add FAT16/FAT32, ATA, AHCI, and NVMe together by
  default.

**Exit gate:** read one small file with bounded RAM and reject malformed media
without corrupting kernel state.

### Phase 5 — Networking

- Pick one network adapter that the target machine actually has. Add only its
  driver and required bus discovery.
- First implement a bounded link layer and a small diagnostic such as link
  status or ICMP echo. Then add a minimal IPv4 path and UDP with fixed packet
  buffers.
- Add DHCP and DNS only when needed. Add TCP as a later feature with explicit
  connection, retransmit, and buffer limits. TLS and a browser are outside the
  32 KiB core unless a separate hardware and memory budget proves otherwise.
- For a machine with no usable NIC, evaluate a serial link as the optional
  low-cost transport rather than compiling an unused Ethernet stack.

**Exit gate:** a peer exchange works on one named adapter; every packet buffer
and driver state object has a fixed maximum; low-memory image and boot peak
remain within budget.

### Phase 6 — Audio

- First test the simplest sound device available on the target. A timer-driven
  tone is the lowest-cost initial feature where the machine supports it.
- For sampled audio, implement one device and one fixed ring buffer with
  bounded sample formats and rate. Avoid a mixer, resampler, codecs, and large
  asset loading until their code and buffer costs are measured.
- Make audio compile-time optional for the 32 KiB profile if it crowds out the
  core or networking.

**Exit gate:** deterministic tone or short PCM playback works without dynamic
allocation, overruns are handled, and the RAM budget still passes.

### Phase 7 — Scheduling, user programs, and permissions

- Keep the tiny profile single-task unless the selected machine has proven
  spare RAM. A scheduler needs task state, stacks, context-switch paths, and
  recovery code.
- If user programs are required, begin with one cooperative process and a
  strict image/input limit. Count its code, stack, and launch buffers against
  RAM; do not promise isolation without the needed MMU/protection hardware.
- Add preemption, multiple processes, and richer permissions only in a
  separately measured larger-RAM profile.

**Exit gate:** the promised task model is explicit, bounded, and recoverable.

### Phase 8 — Hardware expansion and portability

- Add only target-relevant drivers. For the documented PC family, candidates
  include PS/2, PIT/PIC, IDE/PATA, VGA text, PCI enumeration, selected NICs, and
  selected sound cards. USB, AHCI, NVMe, UEFI, ACPI/APIC, and high-resolution
  graphics stay out of the tiny build unless required by its machine.
- Keep modern UEFI/x86-64 support as an optional profile with its own RAM
  requirement; do not force its boot stack, page tables, or drivers into the
  ancient-machine kernel.
- Test each driver on one emulator device and one physical device before
  claiming support.

**Exit gate:** each supported device has a named model, build option, measured
memory cost, and boot/runtime evidence.

### Phase 9 — Release quality and long-term maintenance

- Make builds reproducible and record compiler, target flags, image size,
  linker map, CPU model, firmware, and RAM configuration.
- Keep a feature-to-memory table and update it for every subsystem change.
- Run the minimal boot and memory checks on every change; run device-specific
  checks when their build options are enabled.
- Test the actual oldest machine, media, keyboard and display. Record exact
  failures and fallbacks rather than claiming generic "ancient PC" support.
- Keep documentation aligned with separate tiny and full-feature profiles.

**Exit gate:** a documented release boots on the named old hardware and stays
within its stated RAM cap from loader start through normal use.

## Feature disposition for the 32 KiB profile

| Subsystem | Tiny profile decision | Reason |
|---|---|---|
| Text console | Keep one small output path | Essential diagnostics and use |
| Keyboard | Keep one target-specific path | Essential interaction |
| Timer | Keep only if required | Sleep/timeouts; choose one source |
| Framebuffer back buffer | Remove | Current 3 MiB allocation exceeds the entire cap |
| UEFI and x86-64 high-half boot | Exclude from tiny baseline | Current binaries, mappings and firmware path exceed the target design |
| General heap and page allocator | Replace or omit | Fixed memory map is cheaper at this scale |
| FAT16/FAT32, AHCI and NVMe | Defer | Driver and cache footprint; choose one storage path first |
| Multiple user processes | Defer | Per-process stacks/state consume scarce RAM |
| Networking | Optional after core | One adapter and fixed buffers; complete TCP/IP stack needs a separate budget |
| Audio | Optional after core | One device and small buffer; keep out if it breaks the hard cap |
| USB, SMP, rich GUI | Exclude from initial tiny profile | High complexity and memory cost for the baseline |

## Decisions required before implementation

The 32 KiB total-RAM cap and the preference for the lightest practical build are
fixed requirements. Networking, audio, graphics, filesystems, and user programs
are optional additions; each must remain off in the tiny profile unless it fits
within the measured cap. The one platform fact that still must be named before
writing its loader is the exact first machine/CPU and boot medium. The current
repository's P6/i686 plus legacy BIOS description is only a provisional floor.
