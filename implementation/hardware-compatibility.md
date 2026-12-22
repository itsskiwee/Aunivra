# Hardware compatibility

This table records the tested virtual paths. Physical machines require separate
evidence for each device and firmware combination.

| Component | Tested environment | Limits |
| --- | --- | --- |
| BIOS boot | QEMU PC with x86-64 and i686 profiles | Physical BIOS boot unverified |
| UEFI boot | QEMU Q35 and OVMF, x86-64 | Secure Boot unverified and unsupported |
| CPU | QEMU `max`, older CPU profiles and single-core fallback | Only the boot CPU runs |
| Interrupts | PIC, APIC/IOAPIC, PIT, HPET counter and injected NMI | Hardware machine checks unverified |
| Storage | QEMU ATA, AHCI, NVMe and legacy VirtIO block | NVMe namespace 1 with 512-byte blocks |
| Input | QEMU PS/2 keyboard and mouse | USB input unimplemented |
| Display | QEMU BIOS VBE and UEFI framebuffer | Firmware mode only |
| Network | QEMU legacy VirtIO Ethernet and user networking | Physical LAN unverified |
| Low memory | QEMU tiny i686 profiles | Physical i686 unverified |

Run the corresponding checks in [build and recovery](build-install-recovery.md).
Record the board, CPU, firmware version, device IDs, image checksum, test
commands and serial logs when testing a physical system. Include cold boots,
warm reboots, storage interruption, power controls and sustained operation.
