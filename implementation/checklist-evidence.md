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
| 01 — Boot and initialization | 12 | 4 |
| 02 — CPU architecture and interrupts | 14 | 6 |
| 03 — Physical and virtual memory | 22 | 12 |
| 04 — Processes and threads | 15 | 8 |
| 05 — Synchronization and IPC | 6 | 11 |
| 06 — Multicore processing | 1 | 18 |
| 07 — System calls and ABI | 15 | 6 |
| 08 — Filesystems | 11 | 13 |
| 09 — Storage and block devices | 8 | 14 |
| 10 — Hardware and device drivers | 8 | 25 |
| 11 — Networking | 22 | 10 |
| 12 — Security and isolation | 21 | 13 |
| 13 — Application ecosystem | 11 | 18 |
| 14 — Lightweight operation | 7 | 19 |
| 15 — AI and compute workloads | 5 | 25 |
| 16 — Graphics and display | 1 | 11 |
| 17 — Reliability and debugging | 16 | 15 |
| 18 — Legacy i686 profile | 21 | 3 |
| 19 — Physical hardware verification | 0 | 22 |
| 20 — Release engineering and documentation | 24 | 2 |
| **Total** | **240** | **255** |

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
| Verified boot | `check-verified-boot.py` checks the fail-closed policy and program allowlist. `check-secure-boot.py` signs a loader with a disposable key, enrolls it in QEMU firmware, boots the chain and rejects a modified kernel |
| Timers and interrupts | `check-interrupts.py` checks HPET and two QEMU-injected NMIs per firmware path. Machine-check handling is exercised with a software vector |
| Memory | `check-scheduler.py --stress` checks private and shared mappings, 2 MiB pages, access changes, fork isolation and reclamation |
| File mapping | The scheduler fixture checks private file versions, demand paging, alignment, access permissions, fork isolation, unmapping and a 32 MiB model-sized view. VFS files are limited to 64 MiB |
| Kernel protection | `check-protection.py` inspects effective page permissions and writable aliases under BIOS and UEFI, checks boot and thread stack guards, and exercises the no-NX fallback |
| Processes | Scheduler tests cover limits, CPU time, dispatches, ready-queue latency, pipe inheritance, descriptor duplication and synchronization |
| Polling | Scheduler tests cover nonblocking pipe and UDP readiness, hangup and invalid requests |
| Files | Scheduler tests exercise timestamps and access rules. `check-persistence.py` verifies timestamp preservation across restart and recovery |
| Storage | `check-nvme.py` and `check-virtio.py` exercise write, restart and recovery with virtual devices |
| Networking | `check-network.py` and `--loss` exercise VirtIO, DHCP, DNS, UDP, TCP, bounded retransmission and Ethernet counters against local peers. `NET.ELF stats` displays the counters |
| Parser fuzzing | The host security harness runs deterministic ELF, filesystem snapshot and IPv4/transport mutations and checks rejection and bounded state |
| Privilege boundaries | Scheduler tests check credentials, executable permissions, capabilities, irreversible syscall filtering and inheritance across fork. `check-security-boundaries.py` checks privileged instructions and kernel stack guards on BIOS and UEFI |
| Idle and drivers | `check-idle.py` checks HPET and PIT fallback. `check-minimal.py` boots with optional drivers excluded |
| Reliability | Allocator, C library and short endurance checks run in QEMU. Stress uses one active kernel CPU |
| Release | The release builder generates images, checksums, license notices and a Cargo SBOM. The dependency audit queries OSV for locked registry packages. `check-release-image.py` compares six images from independent clean builds. A disposable GPG key verified development release signing and all 40 checksums |

## Qualifications

The CPU report covers selected feature leaves and named features. Full CPUID
coverage remains open. The machine-check test uses a software exception and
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
