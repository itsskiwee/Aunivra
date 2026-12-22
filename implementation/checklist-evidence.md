# Checklist verification evidence

The [master checklist](master-development-checklist.md) retains the original
495 item names. It includes the checkmarks supplied in the original checklist
and subsequent work. A checkmark for an implementation means the scope below
has been exercised or documented. Original checkmarks were not all independently
re-audited in this pass. Open items remain open when the implementation or
required evidence is missing.

## Status by section

| Section | Checked | Open |
| --- | ---: | ---: |
| 01 — Boot and initialization | 14 | 2 |
| 02 — CPU architecture and interrupts | 15 | 5 |
| 03 — Physical and virtual memory | 22 | 12 |
| 04 — Processes and threads | 15 | 8 |
| 05 — Synchronization and IPC | 6 | 11 |
| 06 — Multicore processing | 2 | 17 |
| 07 — System calls and ABI | 17 | 4 |
| 08 — Filesystems | 14 | 10 |
| 09 — Storage and block devices | 8 | 14 |
| 10 — Hardware and device drivers | 8 | 25 |
| 11 — Networking | 23 | 9 |
| 12 — Security and isolation | 22 | 12 |
| 13 — Application ecosystem | 11 | 18 |
| 14 — Lightweight operation | 12 | 14 |
| 15 — AI and compute workloads | 6 | 24 |
| 16 — Graphics and display | 1 | 11 |
| 17 — Reliability and debugging | 21 | 10 |
| 18 — Legacy i686 profile | 21 | 3 |
| 19 — Physical hardware verification | 0 | 22 |
| 20 — Release engineering and documentation | 24 | 2 |
| **Total** | **262** | **233** |

## Local verification

The [release runner](../scripts/check-release.py) records command exit codes,
elapsed times and log checksums. The extended run is recorded in
`build/vfy-acceptance/checks/results.json`. Later changes were checked in
`build/vfy-stats/delta-checks/results.json` and
`build/vfy-stats/boundary-checks/results.json`. The signed-boot and network
checks are included in the delta run. The shell was also exercised separately.
Earlier runs and retries are recorded under `build/release-checks-*/results.json`
and `build/vfy*/checks*/results.json`.
The isolated snapshots record source hashes in their `snapshot.json` files.
Initial retries caught a BIOS register-restore bug, stale framebuffer test
expectations and source changes during the builds. These build directories are
local, ignored by Git, and can be regenerated.

| Area | Evidence and scope |
| --- | --- |
| Boot inventory | BIOS and UEFI serial logs report CPU, memory, framebuffer, ACPI and PCI segment 0 devices |
| Boot configuration | `check-boot-config.py` exercises custom initialization, recovery, invalid and missing configuration on BIOS and UEFI. Verified boot ignores mutable configuration |
| CPU reporting | `check-cpuid.py` checks bounded raw CPUID enumeration on QEMU max, qemu64 and UEFI. The kernel shell exposes the report with `cpu` |
| CPU discovery | `check-cpu-inventory.py` checks one and four advertised logical processors on BIOS and UEFI. ACPI local APIC and x2APIC entries are counted up to 256. One boot processor is active. Physical core and SMT topology remain open |
| Verified boot | `check-verified-boot.py` checks the fail-closed policy and program allowlist. `check-secure-boot.py` signs a loader with a disposable key, enrolls it in QEMU firmware, boots the chain and rejects a modified kernel |
| Timers and interrupts | `check-interrupts.py` checks HPET and two QEMU-injected NMIs per firmware path. Machine-check handling is exercised with a software vector |
| Memory | `check-scheduler.py --stress` checks private and shared mappings, 2 MiB pages, access changes, fork isolation and reclamation |
| File mapping | The scheduler fixture checks private file versions, demand paging, alignment, access permissions, fork isolation, unmapping and a 32 MiB model-sized view. Shared read-only mappings reuse pages and release them when unmapped. VFS files are limited to 64 MiB |
| Tracing and vectored I/O | Scheduler tests exercise privileged syscall and dispatch tracing, interrupt counters, vectored file and pipe transfers, invalid buffers and blocked reads |
| Kernel protection | `check-protection.py` inspects effective page permissions and writable aliases under BIOS and UEFI, checks boot and thread stack guards, and exercises the no-NX fallback |
| Processes | Scheduler tests cover limits, CPU time, dispatches, ready-queue latency, pipe inheritance, descriptor duplication and synchronization |
| Polling | Scheduler tests cover nonblocking pipe and UDP readiness, hangup and invalid requests |
| Files | Scheduler tests exercise timestamps, access rules, VFS capacity and in-memory consistency, including open unlinked files. A 32 MiB file mapping runs in QEMU. Host tests check the 64 MiB file limit and inject duplicate node IDs. `check-persistence.py` verifies timestamp preservation across restart and recovery |
| Storage | `check-nvme.py` and `check-virtio.py` exercise write, restart and recovery with virtual devices |
| Networking | `check-network.py` and `--loss` exercise VirtIO, DHCP, DNS, UDP, TCP, bounded retransmission and Ethernet counters against local peers. Gateway ICMP echo is exercised in QEMU. `NET.ELF stats` displays counters and `NET.ELF status` shows configuration and resource counts |
| Parser fuzzing | The host security harness runs deterministic ELF, filesystem snapshot and IPv4/transport mutations and checks rejection and bounded state |
| Allocator properties | The host harness compares 25,000 randomized allocation and free operations per allocator mode against page ownership, including address limits and repeated frees |
| Privilege boundaries | Scheduler tests check credentials, executable permissions, reducible identity, network, audit and resource capabilities, irreversible syscall filtering and inheritance across fork. `check-security-boundaries.py` checks privileged instructions and kernel stack guards on BIOS and UEFI |
| Idle and drivers | `check-idle.py` checks HPET and PIT fallback. `check-minimal.py` and `check-minimal-profile.py` boot with optional drivers excluded. The block cache has 64 slots and the shared file cache is limited to 16,384 live pages |
| Reliability | Allocator, C library and short endurance checks run in QEMU. Stress uses one active kernel CPU |
| Size and timing | `check-kernel-size.py` compares full and minimal ELF and loaded sizes against a compiler-specific baseline. `check-performance.py` measures context-switch and syscall cycles in QEMU. Local comparison was run with a 100% tolerance, and timing varies with host load |
| Low-memory pressure | `check-low-memory.py` repeats exhaustion and recovery three times in BIOS guests with 32 and 64 MiB and UEFI guests with 64 and 128 MiB |
| Release | The release builder generates images, checksums, license notices and a Cargo SBOM. The dependency audit queries OSV for locked registry packages. `check-release-image.py` compares six images from independent clean builds. A disposable GPG key verified development release signing and all 40 checksums |

## Qualifications

The named CPU summary covers selected feature leaves. The raw report enumerates
advertised basic, extended and hypervisor leaves with bounded subleaf handling.
The machine-check test uses a software exception and
does not establish behavior on a failing physical CPU. PCI access uses legacy
configuration space and does not provide PCIe ECAM or general BAR allocation.
The TCP implementation supports basic streams, bounded retransmission, flow
control and a basic congestion window. General protocol coverage remains open.

The CI workflow is configured in `.github/workflows/verify.yml`. Hosted execution
has not been verified from this workspace. A local test run cannot establish
physical device support, independent security review, signed release provenance,
or 24-hour and 168-hour endurance. These gates remain open. The current kernel
uses one active CPU, so SMP work remains open.

The Secure Boot test uses temporary keys and virtual firmware. It establishes
the tested chain in QEMU. Production signing identity and enrollment remain
deployment responsibilities. The development signature provides no release
provenance.

## Remaining work

The open items include application and filesystem interfaces, multicore
startup and scheduling, additional device drivers, graphics and compute
support, and expanded security and reliability testing. The CPU inventory
reports enabled logical processors while execution remains on the boot CPU.

Physical boot and device verification require access to the listed machines.
Independent security review, production signing, hosted CI and the 24-hour and
168-hour endurance gates still need their own evidence. The checklist retains
these items as open until that evidence is available.
