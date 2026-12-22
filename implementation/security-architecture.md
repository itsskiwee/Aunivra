# Kernel security architecture

## Scope and threat model

The x86-64 kernel treats userspace code, syscall arguments, disk contents and
network packets as untrusted. The bootloader, firmware, CPU and physical devices
are trusted in the development profile. The optional verified UEFI profile
requires a firmware-authenticated loader and binds the kernel and approved
boot-volume programs to SHA-256 digests. See [verified boot](verified-boot.md).
The BIOS profile and the legacy i686 kernel do not provide the x86-64 isolation
or verified-boot guarantees.

The kernel currently runs on one active CPU. DMA-capable hardware can bypass
page-table isolation. Physical attacks, compromised firmware, malicious devices
and side channels remain outside the protection provided. This implementation
needs independent security review before deployment on hostile networks.

## Checklist status

The entries below describe implemented controls and remaining work. A control
marked partial still has limitations relevant to the supplied checklist.

| Area | Status and scope |
| --- | --- |
| CPU and privilege isolation | x86-64 uses ring 0 and ring 3, a supervisor-only kernel, separate user and kernel stacks, TSS interrupt stacks, restricted interrupt gates and an I/O bitmap that denies userspace I/O. User return frames validate selectors, executable instruction addresses and stack access, and sanitize flags. |
| Memory protection | x86-64 uses separate process roots, supervisor pages, a null-page guard, guarded stacks, checked physical allocation and page invalidation. Kernel code and constants are read-only, the GDT and IDT are sealed after setup, and writable scratch aliases of sealed pages are denied. CR0.WP is checked. NX and W^X depend on CPU NX support. The heap checks slab metadata and allocation state and quarantines freed slots. These checks do not prevent every use-after-free or memory error. |
| System calls | The dispatcher rejects unknown and filtered calls, checks user ranges and permissions, and copies through the process address space. User faults terminate the affected process. A single active CPU and kernel-controlled mappings limit concurrent changes during copies. Each syscall and driver still needs ongoing review for argument and lifetime bugs. |
| Processes and threads | Separate address spaces, bounded process and thread counts, per-process limits, descriptor tables, parent/child message restrictions, credential inheritance and context state switching are implemented. x87/SSE and supported AVX state are saved and restored. Multicore termination and context switching remain open. |
| Hardware protection | CPUID controls NX, SMEP, SMAP and UMIP setup where supported. RDRAND is checked for availability and basic repeated/zero output failures. The kernel restricts its mapping interfaces. An IOMMU and per-core verification are not implemented. Hardware without NX cannot enforce non-executable pages. |
| Exploit mitigation | Anonymous mappings and stacks use hardware-randomized placement when RDRAND is available. Executable image addresses and the kernel remain fixed. The kernel has no compiler stack canaries or reviewed entropy pool. The C userspace library has a separate stack guard with a timing fallback. Address diagnostics require an explicit development feature. |
| Interrupts and exceptions | Restricted gates, dedicated emergency stacks, fault handlers and user-fault containment are exercised in QEMU. NMIs are recorded without taking the normal kernel locks. Physical machine-check behavior remains unverified. |
| Files and storage | VFS records UID, GID and mode, checks directory traversal and read, write and execute permissions, and limits files and descriptors. Executable files are pinned under the filesystem lock and copied from an immutable version. Static ELF loading checks segment ranges and permissions. Verified boot restricts execution to approved boot-volume programs. There is no symbolic-link implementation or general userspace mount interface. Persistent snapshots use checksums for corruption detection without encryption or authentication. |
| Device drivers | Drivers validate device and buffer bounds, use bounded polling and reject invalid responses in several paths. Optional drivers can be compiled out. Driver DMA remains unconfined, and physical-device race and failure testing is outstanding. |
| Concurrency | Interrupt-safe locks protect the heap and physical allocator, with acquire/release ordering. Reference-counted file versions check overflow and underflow. Shared scratch mappings, scheduler state and TLB invalidation assume one active CPU. Cross-core shootdowns and multicore race testing remain open. |
| Boot security | Boot headers, map bounds, region types and ordering, and ELF segments are validated. The verified UEFI build requires Secure Boot enforcement and authenticates the kernel and approved program images. A signed loader must be trusted by firmware. The development loader and BIOS do not authenticate images. |
| Access control | UID, GID, owner/group/other permissions, explicit identity changes, capability restrictions and inherited syscall filters are implemented. Root capabilities cover identity, network configuration, audit access and resource limits. No loadable kernel modules, userspace reboot or time-setting interfaces are exposed. A general mandatory access-control framework remains open. |
| Networking | IPv4 and transport lengths and checksums are checked. Socket, queue and retransmission limits bound several resources. Fragmented IPv4 packets are rejected. Socket access uses process descriptor tables. This stack needs further adversarial and physical-network testing. |
| Denial of service | The kernel bounds processes, threads, descriptors, files, sockets and queues, and uses guarded kernel stacks and scheduler aging. Allocation failures are handled in many user-facing paths. Global resource fairness, exhaustive out-of-memory recovery and hardware timeouts still need review. |
| Rust safety | Unsafe boundaries include documented invariants in the new code, checked allocation arithmetic and pinned dependency versions. Cargo audit and host parser tests are available. The older kernel still needs a complete unsafe, assembly, volatile-access and aliasing audit. Undefined-behavior testing cannot validate hardware interactions. |
| Security auditing | A bounded kernel event history records boot security state, invalid calls, denied access, invalid user buffers and user faults. Events are rate limited and readable only with the audit privilege. The production profile omits kernel address diagnostics. Logs are volatile and are not tamper-evident. |
| Security testing | Automated tests cover syscall and pointer rejection, privilege changes, isolation, page permissions, guarded stacks, allocator stress, boot metadata, and mutated ELF, filesystem and packet inputs. QEMU runs cover BIOS and UEFI paths. Multicore races, physical hardware and long-duration stability require separate evidence. |
| Advanced controls | Syscall filtering, limited capabilities, application restrictions, verified-profile lockdown and heap quarantine exist. KPTI, comprehensive Spectre/Meltdown mitigations, CFI, CET/shadow stacks, TPM/measured boot and a general security policy framework remain open. Kernel modules are unsupported. |

## Long-term evaluation

| Control | Next engineering work |
| --- | --- |
| KPTI and Meltdown | Introduce separate user page tables containing only the entry and exit mappings. Audit every interrupt, exception and syscall transition before enabling it on affected CPUs. |
| Spectre | Establish a CPU and microcode vulnerability policy, review bounds checks and indirect branches, and test the selected compiler and CPU mitigations. Current page permissions provide no general speculative-execution guarantee. |
| CFI and CET | Evaluate compiler CFI for indirect calls and CPU-supported indirect branch tracking and shadow stacks. Extend context switching, exception handling and executable metadata before enforcing them. |
| Mandatory access control | Define object labels, policy rules and enforcement points. Existing UID, GID, capability and syscall checks provide the current policy. |
| TPM and measured boot | Measure the loader, kernel and boot policy into TPM registers and define attestation and recovery procedures. Verified boot authenticates images without providing measurements. |
| Module signing | Keep runtime modules disabled. Any future module loader needs authenticated images and an explicit trust and revocation policy. |
| Sandboxing and lockdown | Use inherited syscall and capability restrictions and the verified boot allowlist today. Add policy management and finer resource limits before treating these as a general sandbox. |
| Heap quarantine | Freed small allocations are poisoned and held in a bounded quarantine. Extend testing to larger allocations and corruption across allocation classes. |

Background references include the Linux documentation for
[page-table isolation](https://docs.kernel.org/arch/x86/pti.html),
[Spectre mitigations](https://docs.kernel.org/admin-guide/hw-vuln/spectre.html)
and [CET shadow stacks](https://docs.kernel.org/arch/x86/shstk.html).

## Security interfaces

Syscalls 79 and 80 read or change the process GID. Syscalls 82 and 83 read or
change a file group. Changing identities or groups requires root and the
identity capability. Dropping UID clears capabilities. Syscall 81 reads one
audit record with the audit capability and UID 0. Syscalls 84 and 85 can only
remove syscall permissions and capabilities. Syscall 86 reports capabilities.
Restrictions are inherited by child processes. See the
[syscall reference](syscall-reference.md) and [SDK](../crates/user-sdk/src/lib.rs).

## Verification

The checks below run locally. QEMU tests require the project toolchain and
firmware. Several scripts rebuild shared files under `build` and `target`.

```powershell
cargo test --locked -p aunivra-boot-protocol --lib
cargo test --locked --manifest-path tests/security-harness/Cargo.toml
python scripts/check-protection.py
python scripts/check-security-boundaries.py
python scripts/check-scheduler.py --stress
python scripts/check-allocator.py
python scripts/check-interrupts.py
python scripts/check-persistence.py
python scripts/check-network.py
python scripts/check-network.py --loss
python scripts/check-verified-boot.py
python scripts/check-secure-boot.py
python scripts/release.py audit
```

The parser harness uses deterministic mutations against the kernel parsers.
The verified-boot check tests rejection when firmware enforcement is disabled,
approved and altered programs, and altered init. Its program checks use a
development loader. The signed-chain check passed in QEMU with a temporary
enrolled certificate and rejected an unsigned loader, altered kernel and altered
init. See [verified boot](verified-boot.md) for tool requirements and deployment
limits. The interrupt test injects NMIs and uses a software
machine-check vector. It cannot establish physical machine-check behavior.
See [SECURITY.md](../SECURITY.md) for reporting.
