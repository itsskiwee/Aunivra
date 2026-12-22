# Known limitations

The x86-64 kernel runs on one CPU. AP startup, cross-core scheduling, TLB
shootdowns and affinity beyond the boot CPU are incomplete. Physical hardware
compatibility and 24-hour and 168-hour endurance remain unverified.
ACPI inventory reports up to 256 enabled logical processors. Physical core and
SMT topology are not yet reported.

The filesystem uses a RAM tree and an optional explicitly synchronized,
checksummed two-slot data volume. It has private and read-only shared VFS file
mappings with a 64 MiB file limit. A global limit of 16,384 live shared file
pages bounds the cache. A page fault that exceeds this limit fails the access.
A general mount framework, links and per-user
disk quotas remain open. File timestamps depend on the firmware CMOS
clock being set to UTC. The two-digit RTC year uses the 1970–2069 window.

The network stack supports a polled legacy VirtIO interface. TCP has bounded
retransmission, flow control and basic congestion handling. Consult the
[ABI reference](x86-64-abi.md) for current transport behavior. DHCP lease renewal, IPv6 and DNS TCP fallback
remain open. No physical Ethernet interoperability is established.

USB, GPU compute, a general driver framework, DMA isolation, a full entropy
pool and kernel ASLR remain open. The optional verified UEFI profile requires
firmware key enrollment and authenticates the kernel. Physical Secure Boot
verification remains open. The firmware framebuffer has no
general mode setting or multi-display support. The C library implements a
limited freestanding subset. The tiny i686 profile has a separate ABI and
feature set.

The [master checklist](master-development-checklist.md) tracks remaining
features. [Security architecture](security-architecture.md) describes the trust
boundaries and deployment limits.
