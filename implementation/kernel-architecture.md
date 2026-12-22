# Kernel architecture

## Boot and execution

The hybrid image carries a BIOS loader, x86-64 and i686 kernels, a FAT16
EFI System Partition, and optional persistent data. BIOS selects the kernel
using CPU capabilities. The UEFI loader enters the x86-64 kernel. The boot
protocol provides the memory map, framebuffer and ACPI pointers. The kernel
validates the handoff before setting up its allocator and interrupt tables.

The x86-64 kernel initializes the GDT, TSS, IDT, interrupt controller, PIT,
optional HPET counter, storage and input. The boot CPU alone runs kernel and
userspace work. The kernel switches CR3 and saves general and extended register
state when entering or leaving a user thread. Interrupts and system calls return
through the scheduler. User faults terminate the affected process.

Key code lives in [main.rs](../crates/kernel/src/main.rs),
[process.rs](../crates/kernel/src/process.rs),
[process_context.rs](../crates/kernel/src/process_context.rs), and
[idt.rs](../crates/kernel/src/idt.rs).

## Memory layout

| Address or range | Purpose |
| --- | --- |
| `0xffffffff80000000` | x86-64 kernel virtual base |
| `0xffff_ffff_8020_0000` | Kernel scratch mapping window |
| `0x0000_0001_0000_0000` to `0x0000_6000_0000_0000` | Anonymous user mapping search range |
| `0x0000_7fff_ffff_f000` | Upper boundary for the first user stack |

The linker separates kernel text, read-only data and writable data. The physical
allocator tracks usable pages from the boot map. The heap uses slabs and
page-backed allocations. User address spaces have separate page tables and
guard pages between thread stacks. Anonymous pages are committed on demand.
Fork uses copy-on-write for private writable pages and preserves explicit shared
backing. Anonymous protections can be changed among no access, read, and
read/write. Anonymous executable mappings are prohibited. Explicit 2 MiB
mappings split into 4 KiB pages when required.

See [process_vm.rs](../crates/kernel/src/process_vm.rs),
[firmware_mapping.rs](../crates/kernel/src/firmware_mapping.rs), and
[heap.rs](../crates/kernel/src/heap.rs). Address ranges can change between
profiles. The i686 profile has a separate [memory map](kernel-feature-roadmap.md).

## Scheduling and synchronization

The scheduler selects ready threads using priority, aging and a configurable
time slice. The PIT drives preemption. When supported, HPET one-shot interrupts
and interrupt-only idle reduce periodic wakeups. A sleeping thread becomes
ready on its deadline or explicit wake. Waiting for a child, thread, mutex,
message or pipe can block the caller. Mutex ownership is checked and lock
cycles are detected. Process limits cover virtual bytes, live threads and
unreaped children. CPU time and ready-queue latency are reported through the
process-info SDK.

Kernel spinlocks and interrupt handling currently assume a single active CPU.
SMP startup, migration, inter-processor interrupts and cross-core TLB shootdowns
remain open. Do not enable additional CPUs without revisiting these assumptions.

## Files and devices

The boot FAT volume is read-only. The RAM filesystem provides directories,
permissions, open descriptions and timestamps. Optional `/data` persistence
uses two checksummed snapshots with explicit synchronization. Device drivers
use bounded operations for supported ATA, AHCI, NVMe and legacy VirtIO paths.
The network stack has bounded queues and a polled legacy VirtIO network path.
See [the ABI](x86-64-abi.md) for interface details and limits.
