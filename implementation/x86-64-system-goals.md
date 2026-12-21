# Aunivra x86-64 system goals

This is the capability target for the general-purpose x86-64 system. The
low-memory i686 build remains a separate, useful profile. Its 128 KiB guest
budget does not set the budget for the full x86-64 system.

The first target is a usable x86-64 system that can boot on older and newer
PCs, run isolated programs, and work with storage and networks. Lightweight
operation is a goal throughout. Compute features build on that foundation.
This document records intended behavior and acceptance criteria. It does not
claim that all of these features are implemented.

## Hardware compatibility

| Area | Older x86-64 PCs | Newer x86-64 PCs |
| --- | --- | --- |
| Boot | Legacy BIOS, where available | UEFI x86-64, including UEFI-only machines |
| CPU | Conservative x86-64 baseline, with optional features detected at runtime | Same baseline, with supported extensions enabled after detection |
| Interrupts and time | PIC and PIT fallback where present | ACPI-discovered APIC/IOAPIC and suitable timers |
| Storage | ATA PIO where available, SATA/AHCI | AHCI and NVMe |
| Input and display | PS/2 and available VGA/VBE paths | USB input and UEFI framebuffer where available |
| Network | Supported legacy adapters and VirtIO for testing | Supported PCIe Ethernet adapters and VirtIO |

Keep boot independent of optional peripherals. Report missing hardware and
choose a supported fallback when one exists. Discover resources before using
them. Verify each path on its own. A successful virtual boot does not establish
physical-board compatibility.

An x86-64 kernel requires a 64-bit-capable CPU. The existing i686 profile is
the path for 32-bit-only machines. Shared user programs and ABI compatibility
between the two profiles require separate work and testing. Document minimum
CPU features and platform requirements for each released profile.

## Capability requirements and acceptance

### 1. Boot and initialization

Support UEFI and BIOS bootloader handoffs, initialize the CPU and kernel,
discover hardware, and validate the boot-time memory map. Provide panic
handling and serial diagnostics when available. Test both boot paths,
malformed handoffs and missing optional devices. Panics should preserve useful
diagnostics even when normal output is unavailable.

### 2. Memory management

Provide physical allocation and reclamation, virtual memory and paging, a
kernel heap, dynamic allocation and deallocation, mapping permissions,
per-process address spaces, page-fault handling, MMIO and usage tracking.
Handle exhaustion without corrupting state. Test allocation, freeing,
fragmentation, invalid frees, mapping rollback, process teardown and faults.

### 3. Processes and threads

Support creation and termination of processes and threads, preemptive
scheduling, context switching, priorities, IPC, synchronization, sleeping and
waking, and SMP. Test concurrent workloads, isolation, fairness, wakeups and
resource cleanup. Enable additional CPUs only after per-CPU state and
cross-CPU synchronization are in place.

### 4. CPU and interrupts

Install the GDT, IDT and TSS, handle exceptions and hardware interrupts, support
APIC and timer interrupts, and retain a usable legacy interrupt path where
available. Detect CPU features and manage FPU, SSE and AVX state when
supported. Test kernel/user transitions, interrupt return and state isolation
across context switches.

### 5. System calls

Define and version a stable ABI for file reads and writes, open and close,
execution, memory mapping and allocation, exit and time retrieval. Validate
permissions, lengths and user pointers for every call. Test invalid calls,
boundary addresses, overflow and inaccessible pages. Extend the ABI without
silently breaking existing programs.

### 6. Storage and filesystems

Provide a VFS, RAM filesystem, persistent filesystem, file and directory
operations, permissions, block devices, caching and storage error handling.
Support SATA/AHCI and NVMe, with legacy storage where needed. Test read/write
persistence, interrupted writes, malformed volumes and device errors. Keep
the existing read-only boot path working during this work.

### 7. Hardware and drivers

Provide PCI/PCIe enumeration, ACPI, keyboard, framebuffer, USB, Ethernet,
hardware timers, a driver interface, DMA management and VirtIO support. Probe
devices safely and bound operations that can hang. Test missing devices,
interrupt routing and DMA ownership. Prioritize hardware needed for boot,
input, storage and networking.

### 8. Networking

Provide a network interface abstraction, Ethernet, ARP, IPv4, ICMP, TCP, UDP,
socket APIs, packet buffers and loopback. Test local and virtual interfaces,
packet validation, buffer exhaustion and connection teardown. Include a
userspace socket test once the API is available.

### 9. Security

Enforce privilege separation, process access control, NX and W^X where the
CPU supports them, stack overflow protection, syscall validation and secure
random generation. Add KASLR with a reliable entropy source. Record the
security limits of older CPUs and define the policy when a protection is
unavailable. Test forbidden accesses and malformed syscall inputs.

### 10. User space

Load static ELF executables, start an initial process, provide standard input,
output and error, pass arguments and environment variables, and provide basic
POSIX compatibility and a userspace shell. Test invalid ELF files, program
startup, I/O and exit status. Document the supported POSIX subset.

### 11. Lightweight operation

Measure kernel memory, idle activity and syscall overhead. Support tickless
idle, lazy allocation, demand paging, copy-on-write, configurable features,
optional drivers, efficient allocators, practical zero-copy I/O, CPU power
management, memory pressure handling and large pages. Compressed memory is
optional. Compare changes under the same workloads and report costs as well as
benefits. Keep a simple fallback when an optimization is unavailable.

### 12. Compute workloads

Support large mappings, SIMD-aware context management, CPU affinity,
NUMA-aware allocation, shared memory, memory-mapped model weights and
asynchronous I/O. Develop GPU and accelerator interfaces, compute scheduling,
memory bandwidth monitoring and energy monitoring as hardware permits.
Validate with representative workloads and report throughput, latency, memory
use and measurement limitations. These features follow the bootable release.

### 13. Reliability and debugging

Provide kernel logs, stack traces, crash dumps, leak detection, assertions,
CPU and memory accounting, and process diagnostics. Automate kernel and QEMU
tests, syscall fuzzing and reproducible builds. Preserve test artifacts and
record which hardware and paths were actually exercised.

## Implementation order

1. Stabilize x86-64 BIOS/UEFI handoff, diagnostics, memory ownership and
   exception handling. Verify the existing boot paths first.
2. Build the process/thread model, preemptive scheduler, isolation, syscall ABI
   and user startup. Add SMP after the single-CPU design is tested.
3. Add VFS, RAM and persistent filesystems, block drivers and usable input.
   Bring up AHCI, NVMe, USB and VirtIO in measured steps.
4. Add Ethernet, the network stack and sockets. Verify with userspace programs.
5. Improve security and efficiency continuously. Add demand paging,
   copy-on-write, tickless idle and other optimizations with regression tests.
6. Add compute and accelerator features against measured workloads.

Security checks and automated tests belong in every stage. Revisit ordering
when a hardware dependency or measured bottleneck warrants it.

## Starting point

The larger kernel already has BIOS and UEFI paths, a boot memory map, physical
page allocation, kernel mappings, exception handling, ACPI interrupt routing
with a PIC fallback, PIT timing, PS/2 input, framebuffer output, read-only boot
file access and an initial x86-64 userspace ELF path. The x86-64 userspace path
supports a cooperative parent and child. It does not yet provide a general
preemptive scheduler or SMP.

The separate tiny i686 profile has preemptive programs, a small application ABI,
IDE storage and optional legacy networking. Its features and tests do not
automatically apply to the x86-64 kernel. See the [current build guide](../README.md)
and [low-memory design](kernel-feature-roadmap.md) for the different profiles.
