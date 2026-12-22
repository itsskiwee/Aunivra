# Driver development guide

Start with the device specification and a reproducible QEMU configuration.
Identify the PCI vendor, device and class through [pci.rs](../crates/kernel/src/pci.rs).
The current PCI path uses legacy configuration access in segment 0. Discovery
alone does not grant ownership of a BAR or DMA buffer.

1. Probe only matching devices. Validate the BAR type, address, size and required
   alignment before mapping registers. Check arithmetic for overflow.
2. Map MMIO through the kernel mapping window. Use volatile accesses and the
   device's specified ordering. Keep persistent mappings in their assigned slots.
3. Allocate DMA buffers with the device's address and alignment constraints.
   Retain ownership until the device has stopped using them. The current drivers
   do not provide an IOMMU or general DMA isolation.
4. Bound every polling loop and report failure. On failure, stop or reset the
   device before releasing buffers when the hardware permits it.
5. Add a disposable QEMU integration test covering normal I/O, missing devices,
   invalid input and timeouts. Exercise BIOS and UEFI where supported.

Useful examples include [virtio_blk.rs](../crates/kernel/src/virtio_blk.rs),
[virtio_net.rs](../crates/kernel/src/virtio_net.rs), and
[storage.rs](../crates/kernel/src/storage.rs). A unified driver framework,
hotplug and MSI/MSI-X support remain future work. Device-specific tests cannot
establish physical compatibility on their own.
