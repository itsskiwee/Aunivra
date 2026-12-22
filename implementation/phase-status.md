# Aunivra x86-64 phase status

This is the current working-tree status for the eight requested phases. A checked
item has an implementation within the scope described here. An unchecked item
is missing or incomplete. The separate i686 profile remains available.

## Phase 1 — Process management

- [x] Process and thread control blocks, unique IDs, parent relationships, lifecycle and cleanup.
- [x] Timer-preemptive round-robin scheduling with priorities, aging and configurable slices.
- [x] General register switching and x87, SSE and available AVX state preservation.
- [x] Atomic operations and interrupt-safe kernel spinlocks.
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
- [x] Explicit private 2 MiB pages, split for fork, partial unmapping and kernel copies.

Anonymous reservations are bounded to 1 GiB per request and shared reservations
to 16 MiB. The reserve policy protects kernel work and cleanup. It has no
general page replacement or swap mechanism. Large pages require contiguous,
aligned physical memory and can fail under fragmentation. The SDK exposes
`map_large` for one 2 MiB page at a time.

## Phase 3 — Application ecosystem

- [x] Versioned x86-64 syscall ABI and Rust userspace SDK.
- [x] Standard descriptors, read/write, duplication, pipes and process waiting.
- [x] Program execution with arguments and environment variables.
- [x] Freestanding C headers, startup code and a small C library.
- [x] C userspace stack protection with a tested failure path.
- [x] Per-process resource limits and scheduling statistics.
- [ ] Broad C standard library compatibility and a complete documented POSIX subset.

The C library covers the functions in [its headers](../crates/libc/include).
The syscall interface and its limitations are described in the
[x86-64 ABI reference](x86-64-abi.md).

## Phase 4 — Storage

- [x] VFS with RAM-backed directories and files, permissions and open-file lifetimes.
- [x] Optional writable persistent data volume with two checksummed snapshots.
- [x] Bounded read-through sector cache, invalidation and cache counters.
- [x] SATA/AHCI, legacy ATA PIO and polled NVMe sector access.
- [x] Polled legacy VirtIO block access.
- [ ] General filesystem recovery beyond the two-slot data volume.

The NVMe path supports namespace 1 with 512-byte logical blocks. Its UEFI
test verifies writes, restart and recovery using a disposable QEMU disk.
The boot filesystem remains read-only. The optional data partition requires an
explicit sync. A failed new snapshot can fall back to the preceding valid slot.
The data volume uses a validated MBR partition of type `0xDA`.

## Phase 5 — Hardware compatibility

- [x] PCI/PCIe configuration enumeration through bridges.
- [x] Existing ACPI discovery, PS/2 input, framebuffer output and AHCI support.
- [x] Legacy VirtIO block and network drivers with bounded DMA buffers.
- [x] CPUID reporting, HPET monotonic time and QEMU NMI handling tests.
- [ ] Unified device driver interface and general DMA management.
- [ ] USB host controllers and USB keyboard and mouse.
- [ ] Physical Ethernet drivers and ACPI power management.
- [ ] Physical hardware verification.

QEMU BIOS and UEFI boots cover the supported virtual paths. Physical hardware
compatibility remains unverified.

## Phase 6 — Networking

- [x] Bounded packet buffers, IPv4 validation, loopback and ICMP echo.
- [x] UDP datagrams and TCP connections, streams and shutdown.
- [x] Userspace socket calls and loopback tests.
- [x] Legacy VirtIO Ethernet, ARP, IPv4 routing and external UDP/TCP.
- [x] Userspace DHCP and DNS clients, SDK helpers and NET.ELF commands.
- [x] Bounded TCP retransmission, backoff, receive windows and basic congestion control.
- [ ] Production network hardening and broad interoperability verification.

The polled VirtIO path was tested with QEMU user networking, including
deliberately dropped TCP SYN and data packets. TCP has bounded buffers and
limited connection handling. DHCP lease renewal, DNS TCP fallback and
physical Ethernet verification remain open. In the user shell, run
`run /AUNIVRA/NET.ELF dhcp` and `run /AUNIVRA/NET.ELF dns <server> <name>`.

## Phase 7 — Multicore and security

- [x] Process credentials with owner, group and other file permissions.
- [x] Inherited, reducible process capabilities and syscall filters, plus bounded security audit records.
- [x] Kernel page permissions and supervisor write protection, with guarded stacks.
- [x] Randomized user mapping bases when hardware randomness is available.
- [x] Optional UEFI loader profile with kernel and approved boot-program digest binding.
- [x] Runtime SMEP and SMAP enablement when supported.
- [x] Hardware random bytes from RDRAND when available, with basic failure checks.
- [x] C userspace stack canaries.
- [x] Deterministic invalid-pointer, overflow and unknown-syscall fuzz cases.
- [x] Single-core fallback with four virtual CPUs exposed.
- [ ] Application processor startup, per-core stacks and scheduler state.
- [ ] Inter-processor interrupts, affinity beyond the boot CPU, migration and load balancing.
- [ ] Kernel stack canaries and kernel address randomization.
- [ ] Entropy collection and a reviewed cryptographic random generator.

Affinity currently accepts only the boot CPU. Random generation fails when the
CPU source is unavailable or fails its checks. The optional verified UEFI
profile requires an enrolled firmware signing key. The kernel authenticates the
approved INIT, SHELL and NET boot images. Other userspace files remain outside
that allowlist. Physical Secure Boot verification remains open.

## Phase 8 — Optimization

- [x] Demand-backed allocations and reclamation of empty slab pages.
- [x] Configurable time slices and avoidance of redundant switches to the same thread.
- [x] Extended-state fallback based on CPU support.
- [x] Context-switch and syscall benchmark harness.
- [x] HPET one-shot idle with interrupt-only wakeup where supported and PIT fallback.
- [x] Compile-time inclusion of NVMe, VirtIO block and VirtIO network drivers.
- [ ] Zero-copy and asynchronous I/O.
- [ ] CPU frequency and power management beyond idle halt.
- [ ] SIMD-aware scheduling.
- [x] Private, demand-populated VFS file mappings for model weights.
- [x] Repeated-build comparison for the x86-64 kernel and UEFI loader.
- [x] Local performance baseline and configurable regression thresholds.

File mappings pin a file version and copy pages on first access. They support
private protection changes, fork and unmapping. Shared file-backed pages and
direct boot-filesystem mappings remain unsupported. VFS files are limited to
64 MiB and the persistent volume has a smaller snapshot limit.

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
python scripts/check-virtio.py
python scripts/check-network.py
python scripts/check-network.py --loss
python scripts/check-interrupts.py
python scripts/check-idle.py
python scripts/check-minimal.py
python scripts/check-libc.py
python scripts/check-protection.py
python scripts/check-verified-boot.py
python scripts/check-endurance.py --seconds 15 --mode both
python scripts/check-endurance.py --seconds 86400 --mode max
python scripts/check-scheduler.py --no-build --stress --cores 4
python scripts/check-reproducible.py
python scripts/check-performance.py --record build/performance-baseline.json
python scripts/check-performance.py --baseline build/performance-baseline.json
```

The endurance runner measures host wall time, repeats the stress workload, sends
F12 to stop and verifies final reclamation. It pins a private disk image for
each run. The 24-hour test was started on 2026-12-22 UTC in BIOS mode. Its
image and SHA-256 are preserved under `build/endurance-tested-*.img` and
`build/endurance-24h-v2-image.sha256`. Progress and errors are recorded in
`build/endurance-24h-v2.stdout.log` and `build/endurance-24h-v2.stderr.log`.
The test must finish before it can be marked passed. Changes after the image was
built require another run. The
current scheduler uses the boot CPU only. Testing with four virtual CPUs
checks fallback behavior. Parallel scheduling verification remains open.

The kernel's default Cargo features enable `nvme`, `virtio-blk` and
`virtio-net`. Use `--no-default-features` to omit them, then add selected
drivers with `--features`. The minimal-build test boots with excluded devices
present and verifies that the scheduler and loopback sockets still work.
