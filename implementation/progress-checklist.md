# Aunivra progress checklist

This is a historical audit. See the [current phase status](phase-status.md)
for the working-tree implementation and verification results.

## Current x86-64 roadmap

Checked items describe the implemented scope. Unchecked items include partial
foundations where noted. Virtual-machine tests cover BIOS and UEFI. Physical
hardware remains unverified.

### Phase 1 — Process management

- [x] Process and thread control blocks.
- [x] Preemptive scheduling with round-robin selection among equal scores.
- [x] General register and interrupt context switching.
- [x] x87, SSE and supported AVX state switching.
- [x] Process and thread priorities with aging.
- [x] Sleep and wakeup handling.
- [x] Kernel spinlocks and process-local mutexes and semaphores.
- [x] Bounded IPC between a process and its direct family.
- [x] Process and thread resource reclamation.

### Phase 2 — Memory management

- [x] General kernel heap with slab classes and page-backed allocations.
- [x] User-space allocation through anonymous mappings and the C library.
- [x] Mapping and unmapping of anonymous ranges.
- [x] Shared mappings inherited across fork.
- [x] Demand-zero paging.
- [x] Copy-on-write for single-threaded fork.
- [x] Physical reserve for kernel work under user memory pressure.
- [ ] Large user pages.

### Phase 3 — Application ecosystem

- [x] Versioned x86-64 syscall ABI.
- [x] Standard file descriptors.
- [x] Standard input, output and error.
- [x] Command-line arguments.
- [x] Environment variables.
- [x] Process execution and waiting.
- [x] Pipes.
- [x] Minimal freestanding C library.
- [x] Rust userspace SDK.
- [x] [Documented ABI and POSIX subset](x86-64-abi.md).

### Phase 4 — Storage

- [ ] General pluggable virtual filesystem layer. The current namespace supports RAM and an optional persistent data mount.
- [x] RAM filesystem.
- [x] Writable persistent data volume with explicit sync and two checksummed slots.
- [x] File and directory operations.
- [x] Owner and other permission bits.
- [x] Bounded read-through block cache with write and flush invalidation.
- [x] Polled NVMe driver for namespace 1 with 512-byte blocks. AHCI and legacy ATA are also available.
- [x] Recovery from an invalid persistent slot using the previous valid slot.

### Phase 5 — Hardware compatibility

- [ ] Full PCI/PCIe enumeration. Bridge-aware legacy configuration access is available.
- [ ] Unified device driver interface.
- [ ] VirtIO drivers.
- [ ] USB host controllers.
- [ ] USB keyboard and mouse.
- [ ] Ethernet drivers.
- [ ] ACPI power management. ACPI interrupt discovery is available.
- [ ] Physical hardware verification.

### Phase 6 — Networking

- [ ] General network interface abstraction. Loopback is available.
- [x] Bounded packet buffering.
- [ ] ARP and IPv4. IPv4 loopback is available.
- [x] ICMP echo on loopback.
- [x] UDP on loopback.
- [ ] General TCP. A synchronous, lossless loopback connection state machine is available.
- [x] Nonblocking socket API for loopback.
- [x] Loopback interface.
- [ ] Userspace DHCP and DNS clients.

### Phase 7 — Multicore and security

- [ ] SMP initialization.
- [ ] Per-core scheduling.
- [ ] CPU affinity across multiple CPUs. The ABI currently accepts the boot CPU only.
- [ ] Scheduler load balancing.
- [ ] General secure random subsystem. Bounded hardware RDRAND is available when supported.
- [x] Process credentials and filesystem ownership.
- [ ] Stack canaries.
- [ ] KASLR.
- [x] SMEP and SMAP when supported by the CPU.
- [x] Deterministic syscall validation fuzz cases for invalid pointers, lengths and unknown calls.

### Phase 8 — Extreme optimization

- [ ] Tickless idle.
- [ ] Configurable kernel features for the x86-64 profile.
- [ ] Optional x86-64 driver inclusion.
- [ ] Zero-copy I/O.
- [ ] Asynchronous I/O.
- [ ] Measured memory allocator optimization.
- [ ] CPU power management.
- [ ] SIMD-aware scheduling.
- [ ] Memory-mapped AI model weights.
- [x] Reproducibility checks for the x86-64 kernel and UEFI loader.
- [x] Performance regression comparisons with configurable thresholds and local QEMU baselines.

The [ABI reference](x86-64-abi.md) describes limits and calling conventions.
Run `python scripts/check-scheduler.py --stress`,
`python scripts/check-persistence.py` and `python scripts/check-libc.py`
for the main userspace and storage checks.
Run `python scripts/check-nvme.py` to verify NVMe I/O, flush and recovery
under UEFI in QEMU.

Run `python scripts/check-reproducible.py` to compare two clean builds.
For performance, record a local baseline with
`python scripts/check-performance.py --record build/performance-baseline.json`,
then compare with
`python scripts/check-performance.py --baseline build/performance-baseline.json`.
The timing measurements include QEMU TCG and userspace overhead.

## Historical audit

The following audit describes commit `8619fb7` and predates the current roadmap.

Audit of commit `8619fb7` on 2026-12-21. The main checklist covers the
[x86-64 system goals](x86-64-system-goals.md). Checked items describe the
implemented scope shown in the text. An unchecked item may have a partial
foundation listed beside it. The separate i686 profile is summarized below.

## 1. Boot and initialization

- [x] BIOS and UEFI loaders hand off to the x86-64 kernel.
- [x] Initialize kernel entry, descriptor tables, memory map and interrupt paths.
- [x] Validate boot information and memory-map bounds.
- [x] Serial output and panic diagnostics.
- [x] Discover ACPI interrupt hardware and the supported storage controller.
- [ ] Broader platform discovery and physical-machine boot verification.

Sources: [kernel entry](../crates/kernel/src/main.rs),
[BIOS loader](../crates/loader-bios/src/main.rs),
[UEFI loader](../crates/loader-uefi/src/main.rs).

## 2. Memory management

- [x] Allocate, track and reclaim physical pages, including boot memory.
- [x] Map kernel and user pages, including MMIO mappings.
- [x] Isolate user address spaces and reclaim them after exit or fault.
- [x] Handle user page faults by terminating the affected process.
- [x] Detect allocator exhaustion and invalid or repeated frees in allocator tests.
- [ ] General kernel heap and dynamic allocation API.
- [ ] User-facing virtual memory allocation and mapping on x86-64.
- [ ] Demand paging, copy-on-write and memory-pressure policy.

Sources: [page allocator](../crates/kernel/src/page_allocator.rs),
[paging](../crates/kernel/src/paging.rs),
[user address spaces](../crates/kernel/src/user_process.rs).

## 3. Processes and threads

- [x] Start and terminate an isolated x86-64 user process.
- [x] Run one cooperative child from the user shell and return to its parent.
- [x] Recover from a user fault or interruption and reclaim its memory.
- [ ] General process and thread creation, preemptive scheduling and context switches.
- [ ] Priorities, IPC, synchronization, and scheduler sleep/wakeup.
- [ ] SMP startup, per-CPU state and cross-CPU synchronization.

The separate i686 scheduler already provides timer preemption, sleeping and
child communication. Those features have not been ported to x86-64.

Sources: [x86-64 process path](../crates/kernel/src/user_process.rs),
[i686 scheduler](../crates/tiny-kernel/src/task.rs).

## 4. CPU and interrupts

- [x] GDT, IDT, TSS and privilege transitions.
- [x] Exception handlers and a dedicated double-fault path.
- [x] ACPI-discovered APIC/IOAPIC routing with PIC fallback.
- [x] PIT timer interrupts and a basic tick counter.
- [x] Detect selected CPU features for APIC and NX use.
- [ ] Full CPU feature reporting and FPU, SSE and AVX context management.
- [ ] Additional timer sources and per-CPU interrupt handling.

Sources: [interrupt tables](../crates/kernel/src/idt.rs),
[interrupt controller](../crates/kernel/src/interrupt_controller.rs),
[timer](../crates/kernel/src/timer.rs).

## 5. System calls

- [x] x86-64 user-to-kernel syscall entry and return.
- [x] Validate user buffers and lengths for existing calls.
- [x] Support output, input events, file listing/reading and child execution.
- [ ] Version and stabilize the x86-64 syscall ABI.
- [ ] General file open/close, streaming read/write, memory mapping, time and
  process-management calls with permission checks.

The i686 profile has its own documented ABI v1. See the
[application ABI](application-abi.md).

## 6. Storage and filesystems

- [x] Read FAT16/FAT32 boot volumes and validate malformed chains.
- [x] Read sectors through x86-64 AHCI DMA or legacy ATA PIO.
- [x] Bound storage operations and report read failures.
- [ ] General VFS, RAM filesystem and writable persistent filesystem on x86-64.
- [ ] File/directory creation, deletion, permissions and a general block cache.
- [ ] NVMe and broader storage-controller support.

The i686 profile has a separate persistent, fixed-size data volume with
checksummed updates and recovery tests. It has no general directory or
permission model.

Sources: [storage](../crates/kernel/src/storage.rs),
[boot filesystem](../crates/kernel/src/boot_files.rs),
[i686 storage](../crates/tiny-kernel/src/files.rs).

## 7. Hardware and drivers

- [x] ACPI MADT parsing and interrupt routing.
- [x] PS/2 keyboard and mouse, firmware framebuffer output and PIT timing.
- [x] PCI discovery for the supported AHCI path and bounded DMA setup.
- [x] Optional legacy IDE, PC speaker and NE2000 drivers in the i686 profile.
- [ ] General PCI/PCIe inventory and driver framework.
- [ ] USB input, VirtIO and supported x86-64 Ethernet drivers.
- [ ] General DMA ownership and additional hardware timers.

Sources: [ACPI](../crates/kernel/src/acpi.rs),
[input](../crates/kernel/src/input.rs), [graphics](../crates/kernel/src/graphics.rs),
[storage](../crates/kernel/src/storage.rs).

## 8. Networking

- [x] i686 opt-in NE2000 Ethernet, ARP, IPv4 ICMP echo and UDP echo on port 7.
- [ ] x86-64 network interface and packet-buffer infrastructure.
- [ ] General IPv4, ARP, ICMP and UDP services, TCP, loopback and socket APIs.
- [ ] Userspace networking tests.

The i686 echo endpoint uses a fixed address and is not a general socket stack.
Sources: [i686 network](../crates/tiny-kernel/src/net.rs),
[NE2000 driver](../crates/tiny-kernel/src/ne2000.rs).

## 9. Security

- [x] Ring-3 isolation and supervisor-only kernel mappings.
- [x] Reject writable and executable ELF segments; use NX for non-executable
  user pages when supported and enabled.
- [x] Validate syscall pointers and contain user faults.
- [x] Guard user stack boundaries and provide a double-fault stack.
- [ ] Process credentials, file permissions and general access control.
- [ ] Secure random generation, KASLR and stack-canary protection.
- [ ] Define and verify the complete security policy for CPUs without NX.

## 10. User space

- [x] Load validated static x86-64 ELF executables and start an initial process.
- [x] Userspace shell with command parsing, file browsing and child launch.
- [x] i686 applications support argument passing and a small Rust API.
- [ ] x86-64 startup arguments, environment variables and standard file descriptors.
- [ ] Document and implement the intended POSIX subset.

Sources: [ELF and process loader](../crates/kernel/src/user_process.rs),
[user shell](../crates/user-shell/src/main.rs),
[i686 application API](../crates/tiny-abi/src/lib.rs).

## 11. Lightweight operation

- [x] Track allocated and reclaimed pages and report kernel memory use.
- [x] Halt the CPU while idle and support optional i686 driver features.
- [x] Scale i686 application capacity with available RAM.
- [ ] x86-64 feature configuration and measured syscall overhead.
- [ ] Tickless idle, lazy allocation, large pages, CPU power management and
  zero-copy I/O where useful.
- [ ] Evaluate compressed memory as an optional feature.

The current PIT still generates periodic interrupts during idle.

## 12. Compute workloads

- [x] Physical-page-backed mappings and basic memory accounting provide an
  initial foundation.
- [ ] Large mappings, SIMD-aware scheduling, CPU affinity, NUMA allocation and
  shared memory.
- [ ] Memory-mapped model weights and asynchronous I/O.
- [ ] GPU/accelerator interfaces, compute scheduling, memory-bandwidth and
  energy monitoring.
- [ ] Measure compute throughput, latency and memory use on representative hardware.

## 13. Reliability and debugging

- [x] Serial logs, panic messages, exception vectors and instruction addresses.
- [x] Automated QEMU boot, allocator and user-process regression scripts.
- [x] i686 application, persistence, fault-injection and preemption tests.
- [x] Pinned Rust toolchains and Cargo lockfile.
- [ ] Stack traces, crash dumps, general leak detection and process diagnostics.
- [ ] CPU utilization accounting and syscall fuzz testing.
- [ ] Verify byte-for-byte reproducible builds across clean environments.

## Compatibility and verification

The following checks were run from a clean temporary checkout of the audited
commit. They use virtual hardware. No physical PC was tested.

| Check | Result |
| --- | --- |
| `scripts/build-hybrid.ps1` | Passed for BIOS x86-64, BIOS i686 and UEFI x86-64 |
| QEMU boot smoke | Passed x86-64 BIOS and UEFI, i686 BIOS, and x86-64 BIOS with ACPI disabled and PIC fallback |
| QEMU x86-64 CPU smoke | Passed BIOS boot and user-process return with `core2duo`, `Opteron_G1` and `qemu64,-nx` |
| `python scripts/check-user-process.py` | Passed BIOS/UEFI syscall, fault, isolation and read-only code tests |
| `python scripts/check-allocator.py` | Passed on BIOS x86-64, BIOS i686 and UEFI |
| `scripts/build.ps1` | Passed for the 128 KiB i686 profiles |
| `python scripts/check-tiny.py` | Passed |
| `python scripts/check-apps.py` | Passed under QEMU TCG |

The allocator test used 32 MiB for BIOS and 64 MiB for UEFI. The boot smoke
used QEMU `max` for x86-64 and `pentium2` for i686. The i686 low-memory tests
also exercised 32 KiB core and 112/128/256 KiB expanded configurations.
The no-NX smoke checks bootability only. Non-executable user data cannot be
enforced by the CPU in that configuration.
These runs did not repeat the WHPX, endurance or physical-hardware checks.

## Next work

1. Add a general x86-64 process/thread model and a single-CPU preemptive scheduler.
2. Extend the x86-64 syscall ABI and add user memory mapping and standard I/O.
3. Build writable filesystems and storage drivers, then add network and USB support.
4. Add SMP and the remaining security and performance features with tests.

See the [system goals](x86-64-system-goals.md) for the full acceptance criteria.
