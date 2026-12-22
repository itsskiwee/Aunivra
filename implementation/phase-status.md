# Aunivra x86-64 phase status

This is the current working-tree status for the eight requested phases. A checked
item has an implementation within the scope described here. An unchecked item
is missing or incomplete. The separate i686 profile remains available.

## Phase 1 — Process management

- [x] Process and thread control blocks, unique IDs, parent relationships, lifecycle and cleanup.
- [x] Timer-preemptive round-robin scheduling with priorities, aging and configurable slices.
- [x] General register switching and x87, SSE and available AVX state preservation.
- [x] Sleep, wake, wait, mutex, semaphore and interrupt-safe kernel spinlock support.
- [x] Mutex cycle detection and diagnostics, process messages and descriptor pipes.
- [x] Independent user address spaces, guarded user and kernel stacks, and user fault termination.

The scheduler currently runs on the boot CPU. Kernel locking is interrupt-safe
on that CPU. Process IDs and thread IDs are allocated monotonically.

## Phase 2 — Memory management

- [x] Demand-backed kernel heap with size-class slabs and page-backed large allocations.
- [x] Anonymous user mappings, partial unmapping, shared mappings and demand paging.
- [x] Copy-on-write fork for single-threaded processes.
- [x] User pointer validation, page permissions and process-specific fault handling.
- [x] Physical reserve under pressure and counters for denied user pages.
- [ ] Large page support.

Anonymous reservations are bounded to 1 GiB per request and shared reservations
to 16 MiB. The reserve policy protects kernel work and cleanup. It has no
general page replacement or swap mechanism.

## Phase 3 — Application ecosystem

- [x] Versioned x86-64 syscall ABI and Rust userspace SDK.
- [x] Standard descriptors, read/write, duplication, pipes and process waiting.
- [x] Program execution with arguments and environment variables.
- [x] Freestanding C headers, startup code and a small C library.
- [x] C userspace stack protection with a tested failure path.
- [ ] Broad C standard library compatibility and a complete documented POSIX subset.

The C library covers the functions in [its headers](../crates/libc/include).
The syscall interface and its limitations are described in the
[x86-64 ABI reference](x86-64-abi.md).

## Phase 4 — Storage

- [x] VFS with RAM-backed directories and files, permissions and open-file lifetimes.
- [x] Optional writable persistent data volume with two checksummed snapshots.
- [x] Bounded read-through sector cache, invalidation and cache counters.
- [x] SATA/AHCI, legacy ATA PIO and polled NVMe sector access.
- [ ] General filesystem recovery beyond the two-slot data volume.

The NVMe path supports namespace 1 with 512-byte logical blocks. Its UEFI
test verifies writes, restart and recovery using a disposable QEMU disk.
The boot filesystem remains read-only. The optional data partition requires an
explicit sync. A failed new snapshot can fall back to the preceding valid slot.
The data volume uses a validated MBR partition of type `0xDA`.

## Phase 5 — Hardware compatibility

- [x] PCI/PCIe configuration enumeration through bridges.
- [x] Existing ACPI discovery, PS/2 input, framebuffer output and AHCI support.
- [ ] Unified device driver interface and general DMA management.
- [ ] VirtIO drivers.
- [ ] USB host controllers and USB keyboard and mouse.
- [ ] Ethernet drivers and ACPI power management.
- [ ] Physical hardware verification.

QEMU BIOS and UEFI boots cover the supported virtual paths. Physical hardware
compatibility remains unverified.

## Phase 6 — Networking

- [x] Bounded packet buffers, IPv4 validation, loopback and ICMP echo.
- [x] UDP datagrams and TCP loopback connections, streams and shutdown.
- [x] Userspace socket calls and loopback tests.
- [ ] Physical or virtual network interface driver, Ethernet and ARP.
- [ ] IPv4 routing, TCP retransmission and external connections.
- [ ] Userspace DHCP and DNS clients.

Sockets currently support loopback only. TCP uses synchronous packet delivery
and bounded buffers. It is unsuitable for unreliable external links.

## Phase 7 — Multicore and security

- [x] Process credentials with owner and other file permissions.
- [x] Runtime SMEP and SMAP enablement when supported.
- [x] Hardware random bytes from RDRAND when available, with basic failure checks.
- [x] C userspace stack canaries.
- [x] Deterministic invalid-pointer, overflow and unknown-syscall fuzz cases.
- [ ] Application processor startup, per-core stacks and scheduler state.
- [ ] Inter-processor interrupts, affinity beyond the boot CPU, migration and load balancing.
- [ ] Kernel stack canaries and KASLR.
- [ ] Entropy collection and a reviewed cryptographic random generator.

Affinity currently accepts only the boot CPU. Random generation fails when the
CPU source is unavailable or fails its checks.

## Phase 8 — Optimization

- [x] Demand-backed allocations and reclamation of empty slab pages.
- [x] Configurable time slices and avoidance of redundant switches to the same thread.
- [x] Extended-state fallback based on CPU support.
- [x] Context-switch and syscall benchmark harness.
- [ ] Tickless idle, configurable kernel features and optional driver inclusion.
- [ ] Zero-copy and asynchronous I/O.
- [ ] CPU power management and SIMD-aware scheduling.
- [ ] Memory-mapped AI model weights.
- [x] Repeated-build comparison for the x86-64 kernel and UEFI loader.
- [x] Local performance baseline and configurable regression thresholds.

## Verification

The scheduler test exercises isolated processes, SIMD state, synchronization,
copy-on-write, shared memory, files, pipes, IPC, sockets and syscall validation.
The stress test holds 100 child processes and 1,000 additional lightweight
threads concurrently, then verifies cleanup and exercises memory pressure.
The printed switch and syscall figures are end-to-end TSC cycle estimates
under QEMU TCG. They include test and transition overhead and should not be
treated as physical CPU latency.

```powershell
python scripts/check-scheduler.py --stress --timeout 120
python scripts/check-persistence.py
python scripts/check-nvme.py
python scripts/check-libc.py
python scripts/check-endurance.py --seconds 15 --mode both
python scripts/check-endurance.py --seconds 86400 --mode max
python scripts/check-scheduler.py --no-build --stress --cores 4
python scripts/check-reproducible.py
python scripts/check-performance.py --record build/performance-baseline.json
python scripts/check-performance.py --baseline build/performance-baseline.json
```

The endurance runner measures host wall time, repeats the stress workload, sends
F12 to stop and verifies final reclamation. It pins a private disk image for
each run. The 24-hour test must finish before it can be marked passed. The
current scheduler uses the boot CPU only. Testing with four virtual CPUs
exposed checks fallback behavior. Parallel scheduling verification remains open.
