# Aunivra Bare-Bones Kernel Feature Roadmap

Status: implementation in progress. This document tracks the order and
acceptance gates for kernel services and optional device features. It does not
claim that all features fit in the 32 KiB profile.

## Goal and scope

Build a dependable x86 kernel for the oldest intended machine, with every byte
accounted for. Keep a minimal bootable profile and add services only when their
hardware, code size, peak memory and runtime memory costs are known.

The 32 KiB physical-RAM limit is a hard requirement for the tiny profile. The
profile uses a legacy boot path and the oldest CPU supported by the selected
machine. UEFI, x86-64, a graphical framebuffer, multiple processes, networking
and audio are optional features. They must be compile-time disabled in the tiny
profile unless measured builds prove they fit together.

The repository's existing vision names P6/i686-era BIOS as its earliest PC
target, while the user requires 32 KiB total RAM. A first tiny image was built
with a 1,471-byte loadable kernel and 2 KiB reserved stack; it reaches the shell
in QEMU at 1 MiB. QEMU's standard PC firmware does not reach the boot sector at
32 KiB. The exact machine/firmware path is therefore the first implementation
gate. See the [32 KiB target plan](32k-ancient-hardware-plan.md).

## What a minimal kernel actually needs

Not every useful kernel needs networking, audio, a filesystem, a scheduler, or
graphics. Those are product features with hardware and memory costs. The base
kernel needs a boot contract, a safe CPU entry path, explicit memory ownership,
a way to report faults, and at least one way to receive diagnostics. Other
services become requirements only when Aunivra's target use case needs them.

| Area | Tiny-core requirement | Optional extension |
|---|---|---|
| Boot and CPU setup | Enter one supported CPU mode and establish a known stack | Additional BIOS/UEFI loaders and CPU generations |
| Memory | Know reserved/usable regions and stay within fixed bounds | Paging, heap, virtual memory, demand paging |
| Fault handling | Report or halt predictably on fatal faults | Recovery, process isolation, debug monitor |
| Diagnostics | Serial or text output | Framebuffer console and graphical shell |
| Input | One target keyboard path if interactive use is required | Mouse, USB HID, hot-plug |
| Time and interrupts | Polling is acceptable for the smallest build; add one clock source if needed | Preemption, APIC/IOAPIC, high-resolution timers |
| Storage/files | Not required for a ROM-only monitor | One block device, read-only filesystem, then writes |
| Scheduler/processes | One foreground kernel task | Cooperative tasks, then isolated user processes |
| Networking | Not required for local boot and shell | One NIC and bounded protocol subset |
| Audio | Not required for a text kernel | PC speaker tone, then one PCM device |
| Graphics | Text output is enough | Framebuffer and GUI in a larger profile |
| Power/platform | Reboot path if the machine supports it | RTC, shutdown, ACPI, USB, SMP |

## Build profiles

### `tiny32k`

The acceptance profile for the 32 KiB target. It has one CPU, no heap, no
framebuffer back buffer, no user processes, and no implicit device discovery.
It includes only the selected boot path, bounded memory layout, fatal-fault
handling, a text or serial console, and the one required input path. A feature
is excluded if it breaches the measured boot-time or run-time limit.

### `ancient-pc`

An optional compatibility profile for the named legacy PC. It may add the
machine's keyboard controller, timer/PIC, storage controller, sound device and
network adapter. Its RAM requirement is measured independently; a PC BIOS may
need more RAM than the kernel's own live allocation.

### `full`

The existing modern path remains separate while the tiny profile is developed.
UEFI, x86-64, ACPI/APIC, AHCI, graphics, and user processes belong here unless a
small-build measurement proves otherwise. A feature in this profile is not
automatically available in `tiny32k`.

## Implementation phases

### Phase 0 — Pin the actual machine and memory contract

- Name the first physical machine, CPU, chipset, firmware version, boot medium,
  memory layout, display, keyboard, storage, NIC and sound device.
- Confirm the 32 KiB cap as total installed RAM. Count firmware/loader scratch,
  loaded code, stack, static state, tables and peak buffers. Report firmware
  reservations separately; they still reduce RAM available to Aunivra.
- Resolve the standard-BIOS blocker: the current QEMU PC firmware cannot start
  the 32 KiB image. Choose a firmware/ROM path that actually exists on the
  target; do not substitute a 1 MiB test and call it a 32 KiB boot.
- Record the minimum CPU instruction set and boot-media access method. Avoid
  assuming CPUID, SSE, PAE, ACPI, APIC, PCI, USB or BIOS extensions until the
  named target proves them.
- Decide which functions are mandatory in the 32 KiB image. The default is a
  useful text kernel with keyboard and fault diagnostics; networking and audio
  are later optional additions.

**Exit gate:** a bootable hardware/emulator configuration and a byte-level
memory map exist. The firmware can load the kernel within the same total-RAM
limit.

### Phase 1 — Small boot and CPU foundation

- Keep the boot sector/ROM stub minimal and load only one kernel image.
- Enter the simplest CPU mode that the target supports. For a true 8086/8088
  target, use 16-bit real-mode code; for a 386-or-newer target, protected mode
  is an option. Do not keep the current high-half x86-64 assumptions in the
  tiny path.
- Establish one bounded stack, known segment state and a fail-safe halt path.
- Emit a short boot marker before complex initialization so a failure can be
  localized to firmware, loader, CPU transition or kernel entry.
- Assert linker load address, image end and maximum sectors. Reject an image
  whose live code/data range overlaps stack or firmware-reserved memory.

**Exit gate:** repeated cold boots on the selected target reach the kernel
entry, with loader peak and loaded image included in the 32 KiB accounting.

### Phase 2 — Memory ownership and fault handling

- Use a fixed memory map and static storage first. Add no general heap until an
  identified feature needs it.
- Keep kernel text/data, writable state, stack, boot scratch, tables and device
  buffers in separate named ranges. Define the owner and lifetime of every
  range.
- Bound stack depth and all queues/buffers. Avoid recursion, unbounded input,
  large automatic arrays and copying entire files or packets.
- Add only the fault/trap entries needed by the selected CPU. Log a compact
  fault code and stop safely; full recovery and per-process exception handling
  come later.
- Add a build-time memory report for file size, loadable bytes, BSS, stack
  reservation and boot peak. Add an assertion that rejects totals over 32 KiB.
- On hardware with no MMU, state clearly that user/kernel memory isolation is
  unavailable. Do not implement page-table structures solely for abstraction.

**Exit gate:** every byte of RAM has an owner; an exhaustion or fatal-fault path
does not corrupt memory or loop unpredictably.

### Phase 3 — Diagnostics, console and basic input

- Select the smallest output path the target actually has: serial, VGA text, a
  ROM monitor, or another fixed console. Use one path in the tiny profile.
- Add a compact panic message, version, memory report and boot status. Avoid
  formatting libraries and large fonts in the low-memory build.
- Add one keyboard driver only if the target supports it. Polling is acceptable
  when its simplicity saves memory; otherwise use one interrupt path.
- Keep the command line fixed-size and expose only built-in diagnostics such
  as `help`, `version`, `mem`, `clear` and `reboot` when supported.
- Handle malformed scan codes, line overflow and missing devices without
  blocking startup.

**Exit gate:** a person can identify the boot stage, enter a command, and get a
bounded error response on the target.

### Phase 4 — Clock, interrupts and idle behavior

- Add a timer only when timeouts, sleep or scheduled work are required. Use the
  target's simplest clock source (for legacy PC, usually PIT) and keep a
  wrap-safe tick counter.
- If using interrupts, initialize exactly one controller, mask unused lines,
  acknowledge each handled interrupt and keep handlers short.
- Retain polling for devices where it is more reliable or smaller. Do not add
  ACPI/APIC routing to the tiny profile unless the actual board requires it.
- Add an idle instruction only after interrupt wake-up is verified; otherwise
  use the target's safe idle loop.

**Exit gate:** timer/input events remain responsive, idle does not lose an
event, and interrupt state remains within the memory budget.

### Phase 5 — Device interface and storage

- Define a tiny compile-time driver interface: initialize, read/write a bounded
  block, poll or handle one event, report device failure. Avoid a dynamic
  object/registry system in `tiny32k`.
- Select one storage controller present on the target. Prefer a simple PIO
  path over DMA when its memory and hardware cost is lower.
- Start with read-only access to one small format or immutable image. Add path
  normalization and bounds checks before file reads.
- Add writes only after defining recovery from partial writes and the extra
  metadata/buffer requirements. Skip AHCI/NVMe/USB storage unless the chosen
  machine needs them.
- Keep boot loading independent from runtime storage when possible; a ROM
  kernel need not bring a filesystem into the core.

**Exit gate:** a small file can be read from the selected device, malformed
media is rejected, and the largest read fits the documented buffer cap.

### Phase 6 — Execution model, syscalls and scheduler

- Keep one kernel foreground task for `tiny32k` unless the machine has proven
  spare RAM and needs concurrent work.
- If applications are required, add one cooperative task first, then a small
  fixed set of tasks with separately measured stacks.
- Add user mode only when the CPU has a suitable protection/MMU model. Define
  a minimal syscall ABI and validate every pointer/length before crossing the
  boundary.
- Add preemption, multiple isolated processes and a general scheduler only in
  profiles whose RAM and CPU features support them.

**Exit gate:** the chosen execution model is explicit, bounded, and can return
from a task fault without corrupting the kernel.

### Phase 7 — Networking

Networking is an optional service, not a universal kernel requirement. Select
the adapter before implementing protocols. Keep the network code out of
`tiny32k` unless its complete code and buffer footprint passes the cap.

1. Add the selected adapter's minimum driver and one bounded transmit/receive
   buffer. Prefer NIC packet RAM or streaming access when the device provides
   it; never allocate an unbounded packet queue.
2. Add Ethernet framing and ARP for IPv4. Validate lengths, checksums, address
   ranges and malformed/truncated frames.
3. Add IPv4 and ICMP echo as the first end-to-end diagnostic.
4. Add UDP with fixed datagram limits. Add DHCP/DNS only if automatic
   configuration and host lookup are needed.
5. Add TCP only if applications need reliable streams. Bound connections,
   retransmit queues, window sizes and timeouts. TLS, certificates and a
   browser are separate large features.
6. Add a small socket API only after the protocol core is stable. Keep policy
   and user services out of the interrupt handler.

**Exit gate:** one named NIC can exchange packets with a peer, malformed
traffic cannot exceed fixed buffers, and measured RAM stays within the profile
cap. If this fails for 32 KiB, networking stays in `ancient-pc` or `full`.

### Phase 8 — Audio

Audio is optional. Begin with the target's simplest sound output and avoid a
general media framework.

1. Add a PC-speaker tone using the timer and speaker gate where available. It
   needs no large sample buffer.
2. Select one actual sound device before adding PCM. Use one sample format,
   one channel count, a fixed DMA/ring buffer and a bounded playback queue.
3. Add start/stop and underrun recovery. Do not add a mixer, resampler, codec
   suite or sound server to the tiny kernel.
4. Put controls and user-facing sound applications in user space when the
   execution model permits it.

**Exit gate:** a short sound plays without overruns on one named device. The
driver, DMA memory and ring buffer are included in the profile budget. If they
do not fit, keep audio out of `tiny32k`.

### Phase 9 — Power, clock and hardware expansion

- Add RTC reading only if wall-clock time is required; keep monotonic timer
  ticks separate from calendar time.
- Add a clean reboot path, then shutdown/power-off only for a documented
  firmware/device method.
- Consider USB, PCI enumeration, additional storage, mouse, and alternate
  display formats one at a time, based on the selected physical machine.
- Keep SMP/multicore and advanced power management outside the first tiny
  profile. They require additional CPU state, locks, stacks and validation.

**Exit gate:** each additional device has an exact supported model, a compile
option, a known failure mode and a measured memory cost.

### Phase 10 — Reliability, security and release

- Validate all external lengths, disk metadata, network frames, syscalls and
  user pointers before access. Use safe defaults and fail closed on malformed
  input.
- Make interrupt/shared state ownership explicit. Keep drivers from writing
  into kernel memory outside their assigned buffers.
- Test boot and reset repeatedly, memory exhaustion, stack high-water marks,
  malformed disk/network data, missing devices and input overflow.
- Verify the actual oldest machine. QEMU proves only its emulated devices and
  firmware path; record board, CPU, firmware, media and RAM for hardware tests.
- Publish a feature table per build profile with image size, peak boot RAM,
  steady RAM, stack high-water mark, device set and known exclusions.

**Exit gate:** release claims match observed hardware results, and the tiny
profile remains within 32 KiB from firmware handoff through normal use.

## Memory and feature admission rules

- The 32 KiB cap is for the complete tiny boot/runtime path, not just the
  kernel allocator or steady-state kernel-owned pages.
- Count firmware scratch, boot code, loaded image, BSS, stack, interrupt/page
  tables, static queues, DMA buffers and temporary copies at peak.
- Keep a safety reserve. A feature is not accepted because it fits only when
  measured in isolation; all enabled features must fit together.
- Prefer compile-time features and one known driver per target. Keep optional
  code and data absent from the tiny image.
- If the core plus a requested network/audio device cannot fit, retain the
  core target and publish a larger-memory profile for that feature.

## Next implementation milestones

Keep the standard kernel text-first and single-core. Keep the tiny image
separate with a 32 KiB total physical RAM acceptance target. Make graphics
and optional drivers compile-time choices. For each supported build, record
image size, peak boot RAM, and steady-state RAM. Include firmware and loader
usage in the tiny target budget.

### 1. Restore and measure the tiny build

- Resolve the unresolved `memcmp` reference in the default and optional-driver
  builds. Check the memory routine configuration used by the regular i686 build.
- Report loaded sections, BSS, stack reservation, and loader scratch. Build the
  default image and the combination with ATA PIO, NE2000, and PC speaker enabled.
- Pick the physical machine and firmware that define the 32 KiB boot contract.
  Record a larger-RAM emulator smoke test separately from measured 32 KiB boot.

**Acceptance:** both configurations link and have size reports. The 32 KiB
profile is accepted when the selected target reaches a prompt within its measured
total memory budget.

### 2. Boot the standard kernel without graphics

- Add an interactive serial console and route diagnostics through it from early
  boot. Keep VGA text as an optional backend for supported legacy machines.
- Make the framebuffer and its 3 MiB back buffer a build option. Verify the
  existing GUI initializes in the graphics-enabled configuration.

**Acceptance:** BIOS x86-64, BIOS i686, and UEFI x86-64 boot to a usable prompt
with graphics disabled. Verify command input, a read-only file operation, fault
output, and memory accounting. Run the existing GUI and shell tests with graphics
enabled.

### 3. Add blocking input and timer waits

- Define syscall results for input, timeout, cancellation, and no device.
  Preserve the existing polling ABI. Use the existing timer and input queue to
  support waiting in the foreground process before introducing scheduling.
- Check for queued events and enter idle without losing an interrupt between
  the check and sleep. Have the user shell report unavailable input once and
  return control.

**Acceptance:** an idle shell stops polling. Input, timer expiry, cancellation,
and missing-device behavior each have a regression check.

### 4. Add a bounded read-only block-device interface

- Use one interface for ATA PIO and AHCI. Define capacity, logical sector size,
  supported transfer sizes, and errors for missing devices, timeouts, and I/O
  failures. Keep filesystem parsing above the device interface.
- Define recovery after a failed command and check that the next request either
  succeeds or receives a clear device-unavailable result.

**Acceptance:** FAT16/FAT32 reads work on the applicable backends. Test
out-of-range requests, missing media, and recovery or clean failure after errors.

### 5. Generalize process lifecycle

- Replace the single nested child slot with a bounded process table and explicit
  runnable, blocked, and exited states. Return child status through a wait
  operation. Define ownership of address spaces, stacks, and input focus.
- Start with cooperative scheduling on one CPU. Add timer preemption when
  concurrent CPU-bound applications are part of the target use case.

**Acceptance:** a parent can wait for exit, a blocked process can wake, and
repeated exit, fault, and cancellation return memory usage to baseline.

## First implementation batch

Implement milestones 1 and 2. Add a repeatable regression command for the two
tiny build configurations, the three standard boot configurations, and the
graphics-enabled shell. Use measured image and RAM deltas when deciding which
features ship by default.

Select later drivers using the first physical targets. USB HID is a priority
where PS/2 input is unavailable, and NVMe is a priority where the system disk
requires it. Plan writable storage once an application needs persistence.
