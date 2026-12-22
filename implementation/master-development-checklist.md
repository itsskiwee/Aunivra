# Aunivra — Master development checklist

Original item wording is preserved. See [verification evidence](checklist-evidence.md) for tested scope, qualifications and remaining gates.

## 01 — Boot and initialization

- [x] BIOS bootloader integration
- [x] UEFI bootloader integration
- [x] x86-64 long mode initialization
- [x] GDT, IDT and TSS initialization
- [x] Boot information validation
- [x] Physical memory map discovery
- [x] Serial debugging output
- [x] Kernel panic handler
- [x] ACPI interrupt discovery
- [x] Legacy PIC fallback
- [ ] Multiboot2 compatibility (optional)
- [x] UEFI Secure Boot support
- [x] Boot configuration interface
- [x] Boot recovery mode
- [x] Boot-time hardware inventory
- [ ] Physical-machine boot verification

## 02 — CPU architecture and interrupts

- [x] Hardware interrupt handling
- [x] CPU exception handling
- [x] Dedicated double-fault stack
- [x] APIC and IOAPIC routing
- [x] PIT timer interrupts
- [x] Ring-0 and Ring-3 transitions
- [x] General register context switching
- [x] x87 context preservation
- [x] SSE context preservation
- [x] Supported AVX context preservation
- [x] Comprehensive CPUID feature reporting
- [ ] Local APIC timer
- [x] HPET timer support
- [ ] Invariant TSC support
- [x] High-resolution monotonic clock
- [ ] Per-CPU interrupt handling
- [ ] Interrupt affinity
- [x] NMI handling verification
- [x] Machine-check exception handling
- [ ] CPU microcode update support

## 03 — Physical and virtual memory

- [x] Physical page allocation
- [x] Physical page reclamation
- [x] Boot memory reclamation
- [x] Virtual memory mapping
- [x] Independent process address spaces
- [x] MMIO mappings
- [x] Kernel heap
- [x] Slab allocation classes
- [x] Page-backed heap allocations
- [x] Anonymous memory mapping
- [x] Memory unmapping
- [x] Demand-zero paging
- [x] Single-threaded fork copy-on-write
- [x] Shared mappings inherited across fork
- [x] Kernel physical memory reserve
- [x] User page fault containment
- [x] Allocator exhaustion detection
- [x] Invalid and repeated free detection
- [x] Large 2 MiB pages
- [ ] Optional 1 GiB pages
- [x] File-backed memory mapping
- [ ] General shared memory objects
- [ ] Multithreaded fork semantics
- [x] Memory protection changes through mprotect
- [ ] Advanced page reclamation
- [ ] Memory pressure notifications
- [ ] Configurable OOM policy
- [ ] Memory fragmentation diagnostics
- [x] Per-process memory limits
- [ ] Optional compressed memory
- [ ] Optional swap support
- [ ] NUMA-aware allocation
- [ ] TLB shootdowns across CPUs
- [ ] Memory allocator performance optimization

## 04 — Processes and threads

- [x] Process control blocks
- [x] Thread control blocks
- [x] Preemptive scheduling
- [x] Round-robin selection among equal scores
- [x] Process priorities
- [x] Thread priorities
- [x] Priority aging
- [x] Sleep and wakeup handling
- [x] Process and thread resource reclamation
- [x] Process execution and waiting
- [x] Process fault containment
- [ ] General process signals
- [ ] Signal handlers
- [ ] Process groups
- [ ] Sessions and job control
- [ ] Thread-local storage verification
- [x] Process resource limits
- [x] CPU time accounting
- [x] Process statistics interface
- [x] Scheduler latency measurement
- [ ] Priority inversion mitigation
- [ ] Optional real-time scheduling policy
- [ ] High-resolution process timers

## 05 — Synchronization and IPC

- [x] Kernel spinlocks
- [x] Process-local mutexes
- [x] Process-local semaphores
- [x] Bounded direct-family IPC
- [x] Pipes
- [ ] General IPC endpoints
- [ ] Cross-process synchronization
- [ ] Named pipes
- [ ] Condition variables
- [ ] Futex-style synchronization
- [ ] Read-write locks
- [ ] Message queues
- [ ] Event notification interface
- [x] Deadlock diagnostics
- [ ] Interrupt-safe locking verification
- [ ] Lock-order validation
- [ ] SMP-safe atomic and memory ordering verification

## 06 — Multicore processing

- [x] Discover available CPU cores
- [ ] Application processor startup
- [ ] Per-CPU kernel stacks
- [ ] Per-CPU GDT and TSS
- [ ] Per-CPU kernel data
- [ ] Per-core scheduler queues
- [ ] Inter-processor interrupts
- [ ] Cross-core synchronization
- [ ] Thread migration
- [ ] CPU affinity across cores
- [ ] Scheduler load balancing
- [ ] Cross-core TLB invalidation
- [ ] SMP-safe memory allocation
- [ ] SMP-safe device access
- [ ] CPU topology detection
- [ ] SMT awareness
- [ ] NUMA topology discovery
- [x] Single-core fallback verification
- [ ] Multicore endurance testing

## 07 — System calls and ABI

- [x] Versioned x86-64 syscall ABI
- [x] User-to-kernel syscall entry and return
- [x] User buffer and length validation
- [x] Standard file descriptors
- [x] Standard input, output and error
- [x] Process execution and waiting
- [x] Anonymous memory allocation syscalls
- [x] Process credentials
- [x] Complete syscall reference
- [x] Stable ABI compatibility policy
- [ ] General ioctl interface
- [x] File descriptor duplication verification
- [x] File descriptor inheritance verification
- [x] Polling and event multiplexing
- [x] Vectored I/O
- [ ] Asynchronous I/O interface
- [x] High-resolution time syscalls
- [x] Resource usage syscalls
- [ ] Comprehensive syscall error semantics
- [x] System call tracing
- [ ] Syscall performance optimization

## 08 — Filesystems

- [x] Read FAT16 and FAT32 boot volumes
- [x] Malformed FAT chain validation
- [x] RAM filesystem
- [x] Writable persistent data volume
- [x] File and directory operations
- [x] Owner and other permission bits
- [x] Explicit filesystem synchronization
- [x] Checksummed persistent slots
- [x] Recovery from an invalid persistent slot
- [ ] General pluggable VFS
- [ ] Filesystem mount and unmount
- [ ] General filesystem driver interface
- [ ] Writable FAT32 support
- [ ] Optional ext2 or ext4 support
- [x] File-backed memory mapping
- [ ] Symbolic links
- [ ] Hard links
- [x] File metadata and timestamps
- [x] Filesystem capacity reporting
- [ ] Filesystem quotas
- [x] Filesystem consistency checking
- [ ] Crash-consistency guarantees
- [x] Large file support verification
- [ ] Concurrent filesystem access testing

## 09 — Storage and block devices

- [x] Legacy ATA PIO
- [x] AHCI SATA DMA
- [x] Bounded storage operations
- [x] Storage read failure reporting
- [x] Bounded read-through block cache
- [x] Cache write and flush invalidation
- [x] Polled NVMe namespace 1 support with 512-byte blocks
- [ ] General block device abstraction
- [ ] Multiple NVMe namespaces
- [ ] 4 KiB logical block support
- [ ] Interrupt-driven NVMe queues
- [ ] Asynchronous storage requests
- [ ] Scatter-gather DMA
- [ ] GPT partition discovery
- [ ] MBR partition discovery
- [ ] Storage device hotplug
- [ ] USB mass storage
- [x] VirtIO block devices
- [ ] TRIM and discard support
- [ ] Storage timeout and reset recovery
- [ ] Storage throughput benchmarking
- [ ] Physical SSD and HDD verification

## 10 — Hardware and device drivers

- [x] ACPI MADT parsing
- [x] PS/2 keyboard
- [x] PS/2 mouse
- [x] Firmware framebuffer
- [x] Bridge-aware legacy PCI configuration access
- [x] PCI discovery for supported storage
- [x] Bounded storage DMA setup
- [ ] Full PCI and PCIe enumeration
- [ ] PCIe ECAM access
- [ ] PCI BAR resource management
- [ ] Unified device driver framework
- [ ] Device registration and removal
- [ ] General DMA ownership
- [ ] MSI and MSI-X interrupts
- [ ] IOMMU support
- [ ] VirtIO device framework
- [ ] USB UHCI controller
- [ ] USB OHCI controller
- [ ] USB EHCI controller
- [ ] USB xHCI controller
- [ ] USB enumeration
- [ ] USB hub support
- [ ] USB HID keyboard
- [ ] USB HID mouse
- [ ] USB mass storage driver
- [ ] USB hotplug
- [ ] Intel Ethernet driver
- [ ] Realtek Ethernet driver
- [x] VirtIO network driver
- [ ] ACPI power management
- [ ] Battery status interface
- [ ] Thermal sensor interface
- [ ] Physical hardware compatibility database

## 11 — Networking

- [x] Bounded packet buffering
- [x] IPv4 loopback
- [x] ICMP echo on loopback
- [x] UDP on loopback
- [x] Nonblocking loopback socket API
- [x] Loopback interface
- [ ] General network interface abstraction
- [ ] Physical Ethernet frame transmission and reception
- [x] MAC address management
- [x] ARP
- [x] General IPv4 stack
- [x] IPv4 routing
- [x] External ICMP support
- [x] External UDP support
- [ ] General TCP implementation
- [x] TCP retransmission
- [x] TCP congestion control
- [x] TCP flow control
- [x] TCP connection timeout handling
- [x] Network checksum validation
- [ ] IPv4 fragmentation and reassembly
- [x] DHCP client in userspace
- [x] DNS resolver in userspace
- [ ] IPv6 support
- [x] Network configuration interface
- [x] Socket polling integration
- [x] Network interface statistics
- [ ] Network packet filtering
- [ ] Network buffer exhaustion handling
- [ ] Network throughput benchmarking
- [x] Network fuzz testing
- [ ] Physical LAN interoperability testing

## 12 — Security and isolation

- [x] Ring-3 user isolation
- [x] Supervisor-only kernel mappings
- [x] User syscall pointer validation
- [x] User fault containment
- [x] Reject writable and executable ELF segments
- [x] NX protection when supported
- [x] User stack boundary protection
- [x] Dedicated double-fault stack
- [x] Process credentials
- [x] Filesystem ownership
- [x] SMEP when supported
- [x] SMAP when supported
- [x] Deterministic invalid-syscall fuzz cases
- [ ] Complete no-NX security policy
- [ ] General secure random subsystem
- [ ] Entropy collection and conditioning
- [ ] Kernel stack canaries
- [ ] Userspace ASLR
- [ ] Kernel ASLR
- [ ] Comprehensive W^X enforcement
- [x] Kernel read-only data protection
- [x] Kernel stack guard verification
- [x] Privilege escalation regression tests
- [ ] Comprehensive permission model
- [x] Capability-based access controls (optional)
- [x] Executable integrity verification
- [x] Secure Boot integration
- [ ] Speculative execution mitigation policy
- [ ] DMA isolation
- [ ] Coverage-guided syscall fuzzing
- [x] ELF loader fuzzing
- [x] Filesystem parser fuzzing
- [x] Security vulnerability reporting policy
- [ ] Independent security review

## 13 — Application ecosystem

- [x] Validated static x86-64 ELF loading
- [x] Initial userspace process
- [x] Userspace command shell
- [x] Command parsing
- [x] File browsing
- [x] Child application launch
- [x] Command-line arguments
- [x] Environment variables
- [x] Minimal freestanding C library
- [x] Rust userspace SDK
- [x] Documented ABI and POSIX subset
- [ ] Dynamic ELF loading
- [ ] Shared libraries
- [ ] Dynamic linker
- [ ] Expanded libc compatibility
- [ ] POSIX threading support
- [ ] Standard C application toolchain
- [ ] Standard Rust application target
- [ ] Application debugging interface
- [ ] Terminal and TTY subsystem
- [ ] Shell job control
- [ ] Shell redirection and pipelines verification
- [ ] Core command-line utilities
- [ ] Application packaging format
- [ ] Package manager in userspace
- [ ] Init and service manager in userspace
- [ ] Application compatibility test suite
- [ ] Port a substantial third-party C application
- [ ] Port a substantial third-party Rust application

## 14 — Lightweight operation

- [x] Physical page usage tracking
- [x] Page reclamation reporting
- [x] CPU halt during idle
- [x] Tickless idle
- [x] Compile-time x86-64 feature selection
- [x] Optional x86-64 driver inclusion
- [x] Minimal kernel build profile
- [x] Bounded kernel caches
- [x] Configurable resource limits
- [ ] Per-subsystem memory accounting
- [ ] Zero-copy I/O
- [ ] Reduced interrupt overhead
- [x] Efficient context switching benchmarks
- [ ] Reduced syscall overhead
- [ ] Memory fragmentation optimization
- [ ] CPU frequency scaling
- [ ] CPU idle power states
- [ ] Thermal management
- [ ] Optional compressed memory evaluation
- [ ] Optional driver loading architecture
- [x] Low-memory stress testing
- [x] Kernel binary size regression checks
- [ ] Idle RAM regression checks
- [ ] Idle CPU regression checks
- [ ] Boot-time regression checks
- [ ] Energy consumption benchmarking

## 15 — AI and compute workloads

- [x] Physical-page-backed memory mappings
- [x] Basic memory accounting
- [x] Supported SIMD context preservation
- [x] Large model memory mappings
- [x] File-backed model weight loading
- [x] Read-only shared model weights
- [ ] SIMD-aware scheduling
- [ ] CPU affinity for compute workers
- [ ] NUMA-aware compute memory allocation
- [ ] Large-page model allocations
- [ ] Asynchronous model loading
- [ ] Zero-copy compute buffers
- [ ] Memory bandwidth monitoring
- [ ] CPU performance counter access
- [ ] Compute workload profiling
- [ ] GPU device discovery
- [ ] GPU memory management infrastructure
- [ ] GPU compute driver infrastructure
- [ ] Accelerator device abstraction
- [ ] Optional NPU support
- [ ] Compute workload scheduling
- [ ] Userspace inference runtime port
- [ ] llama.cpp compatibility evaluation
- [ ] BLAS library compatibility
- [ ] CPU inference benchmarking
- [ ] Quantized model inference verification
- [ ] Tokens-per-second measurement
- [ ] Time-to-first-token measurement
- [ ] Energy per generated token measurement
- [ ] Comparison against minimal Linux on identical hardware

## 16 — Graphics and display

- [x] Firmware framebuffer output
- [ ] General display device abstraction
- [ ] Display mode management
- [ ] Multiple display support
- [ ] Framebuffer mapping for authorized userspace
- [ ] Basic 2D acceleration interface
- [ ] GPU display driver
- [ ] Userspace compositor interface
- [ ] Font rendering in userspace
- [ ] Optional lightweight graphical shell
- [ ] Display power management
- [ ] Physical display compatibility testing

## 17 — Reliability and debugging

- [x] Serial kernel logging
- [x] Panic diagnostics
- [x] Exception vector reporting
- [x] Fault instruction address reporting
- [x] Automated QEMU boot tests
- [x] Allocator regression tests
- [x] User process regression tests
- [x] Deterministic syscall validation tests
- [x] Pinned Rust toolchains
- [x] Cargo lockfile
- [x] Reproducibility checks for kernel and UEFI loader
- [x] Configurable performance regression comparisons
- [ ] Kernel stack traces
- [ ] Symbolized panic reports
- [ ] Crash dumps
- [ ] General kernel memory leak detection
- [x] Per-process diagnostics
- [x] CPU utilization accounting
- [x] Kernel tracing
- [x] Scheduler event tracing
- [x] Interrupt statistics
- [ ] Storage error statistics
- [x] Network diagnostics
- [ ] Watchdog support
- [ ] Fault injection across subsystems
- [x] Property-based allocator tests
- [x] Concurrency stress testing
- [ ] Continuous integration test matrix
- [ ] 24-hour endurance testing
- [ ] 168-hour endurance testing
- [x] Reproducibility verification for complete release images

## 18 — Legacy i686 profile

- [x] BIOS i686 boot support
- [x] Timer preemption
- [x] Process sleeping
- [x] Child communication
- [x] Documented i686 ABI v1
- [x] Small Rust application API
- [x] Application argument passing
- [x] Checksummed persistent data volume
- [x] Optional legacy IDE driver
- [x] Optional PC speaker driver
- [x] Optional NE2000 driver
- [x] Fixed-address ARP and IPv4 echo services
- [x] ICMP and UDP echo support
- [x] Optional driver features
- [x] Low-memory application capacity scaling
- [x] 32 KiB core configuration testing
- [x] 112/128/256 KiB expanded configuration testing
- [ ] Physical i686 machine verification
- [x] Explicit minimum CPU instruction-set requirements
- [x] Legacy hardware compatibility matrix
- [x] Documented feature differences from x86-64
- [x] Independent i686 release images
- [ ] Independent i686 performance benchmarks
- [ ] Long-duration low-memory testing

## 19 — Physical hardware verification

- [ ] Legacy BIOS physical boot
- [ ] Modern UEFI physical boot
- [ ] Single-core physical CPU testing
- [ ] Multicore physical CPU testing
- [ ] Older Intel CPU testing
- [ ] Older AMD CPU testing
- [ ] Modern Intel CPU testing
- [ ] Modern AMD CPU testing
- [ ] Physical SATA storage testing
- [ ] Physical NVMe storage testing
- [ ] Physical USB keyboard and mouse testing
- [ ] Physical Ethernet testing
- [ ] Integrated GPU display testing
- [ ] Dedicated GPU display testing
- [ ] Low-memory physical boot testing
- [ ] Repeated cold boot testing
- [ ] Repeated warm reboot testing
- [ ] Physical storage power-loss recovery testing
- [ ] ACPI shutdown testing
- [ ] ACPI reboot testing
- [ ] Suspend and resume testing
- [ ] Physical hardware endurance testing

## 20 — Release engineering and documentation

- [x] Documented x86-64 system goals
- [x] Documented x86-64 ABI and POSIX subset
- [x] Documented i686 ABI
- [x] Development progress checklist
- [x] Kernel architecture documentation
- [x] Memory layout documentation
- [x] Scheduler design documentation
- [x] Driver development guide
- [x] Security architecture documentation
- [x] Threat model
- [x] Application development guide
- [x] Build-from-source guide
- [x] Installation guide
- [x] Recovery guide
- [x] Hardware compatibility list
- [x] Known limitations document
- [x] Release versioning policy
- [x] Open-source licensing audit
- [x] Third-party dependency audit
- [x] Software bill of materials
- [ ] Signed release artifacts
- [x] Release checksums
- [x] Automated release builds
- [x] Public issue reporting process
- [x] Contribution guidelines
- [ ] Stable v1.0 release acceptance tests
