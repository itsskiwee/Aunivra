# Aunivra low-memory kernel

The target is **128 KiB of total guest RAM**. The default machine is a QEMU i440FX PC with one Pentium II CPU, the local APIC disabled, dual 8259 PICs, PIT, COM1 and an i8042 keyboard controller. The expanded build sizes the ring-3 task table from usable RAM. See [building and running](../README.md) and the [application ABI](application-abi.md).

## Boot and memory

The reset vector jumps to a 16-bit stub at `f000:0000`. It copies the loader and a sector-rounded kernel from ROM. The separate BIOS disk entry uses INT 13h extended reads for the same payload and selects VGA text mode. Both enter flat 32-bit protected mode, fill the kernel stack with a sentinel and call the entry at `0x1000`. The image packer checks the kernel segments, entry point and size. BSS arrives as zero-filled bytes, with no scratch copy in RAM.

| Physical range, end excluded | Contents |
| --- | --- |
| `0x0000..0x1000` | Unused on ROM boot. Reserved for firmware on BIOS boot |
| `0x1000..0x7000` | Kernel window. The loader copies only occupied sectors |
| `0x7000..0x7400` | Gap |
| `0x7400..0x7c00` | 2,048-byte kernel stack including traps |
| `0x7c00..0x7e00` | Loader and GDT |
| `0x7e00..0x8000` | Gap |
| `0x8000..0x9000` | Legacy flat program only |
| `0x9000..0xb000` | Page directory and page table while running a task |
| `0xb000..0x1f000` | At 128 KiB, 20 pages for private ELF text, data and stacks |
| `0x1f000..0x20000` | At 128 KiB, task records and page allocation map |

The ROM reads QEMU fw_cfg RAM size. BIOS boot uses INT 12h and E820. The pool uses conventional memory below 640 KiB and contiguous RAM starting at 1 MiB up to a 2 GiB ceiling. Metadata grows with the pool and occupies its upper end. See the [virtual layout](application-abi.md) for permissions and guards.

The core occupies seven sectors and the expanded kernel occupies 45 sectors including 3,068 bytes of zero fill. The legacy page and ELF areas are mutually exclusive.

At 128 KiB the reserved 6 KiB core and 117 KiB expanded maximum exclude address gaps, ROM, device memory and host emulator overhead. The runner uses 112 KiB as the smallest tested expanded QEMU setting. The `mem` command reports the linked kernel size and observed kernel stack high-water mark. This measurement covers exercised paths only.

## Kernel services

- Core commands are `help`, `version`, `mem`, `uptime`, `clear` and `reboot`. COM1 runs at 115200 8N1. The PS/2 driver handles translated US scan set 1. The command limit is 48 bytes in the core and 96 with storage. IRQ0 wakes the idle CPU at 100 Hz. The 32-bit tick count and displayed uptime wrap after about 497 days.
- `storage-ata-pio` adds `disk`, `readsector LBA`, `ls`, `cat NAME`, `ls data`, `save data/NAME TEXT` and `rm data/NAME`. A save replaces the whole file. Omitted text saves an empty file. Reads and writes use 512-byte LBA28 PIO sectors on the primary IDE channel. Busy operations yield to the timer after a short poll and time out at 30 seconds.
- `programs` includes storage and adds `run NAME.elf [arguments]`. The optional `init` feature starts `init.elf` from the boot volume. Timer interrupts and `int 0x30` return to a round-robin scheduler on the kernel stack. User exceptions terminate the application. A kernel exception reports its vector and error and halts.
- `audio-pc-speaker` adds `beep`. PIT channel 2 drives an 880 Hz tone for 12 timer ticks.
- `network-ne2000` adds `net` and `netpoll`. The ISA adapter at port 0x300 stays idle until `net`. It answers ARP, ICMP echo and UDP echo on port 7 at 10.0.2.15/24. IPv4 options and fragments are dropped. There is no general socket API. The runner restricts QEMU user networking. The packet test uses a private loopback peer.

## Storage layout and recovery

**Primary master.** The 64 KiB image holds the boot sector at LBA 0, up to 48 kernel sectors and a flat read-only ustar archive at LBA 49. Its 39.5 KiB includes file headers, sector padding and two terminating sectors. There are at most 32 entries of up to 32 KiB each, subject to the total capacity. The kernel has no write command for this disk.

**Primary slave.** The writable disk must have exactly 256 sectors and a valid `AUNIFS01` directory. The runner creates a blank image with [init-data.py](../scripts/init-data.py) once. It never reformats an existing disk. The first two sectors contain alternate copies of a directory with a generation number, CRC32 and 12 slots. Each slot owns two fixed banks of eight sectors, beginning at LBA `2 + 16 * slot`. The remaining sectors are unused. A directory entry stores the name, length, active bank and CRC32 of the file bytes.

A save writes and flushes the inactive bank, writes a new directory to the other metadata sector, then flushes again. Deletion publishes a directory with an empty slot. Reopening selects the newest valid directory, with wraparound at 32 bits. An incomplete directory update leaves the older valid copy available. A bad file checksum rejects the read. A failed final flush leaves durability uncertain. Reopen and verify before retrying. Deleted data is not securely erased.

## Verification

Run these from the repository root after `.\scripts\build.ps1`. Each test creates its own temporary images.

| Command | Checks |
| --- | --- |
| `python scripts/check-tiny.py` | Actual guest RAM, unused memory, core at 32 and 128 KiB, expanded at 128 KiB, idle, interrupts, reboot, absent devices, corrupt boot archive, PC speaker samples, NE2000 echo and legacy binary faults |
| `python scripts/check-apps.py` | Preemption, interprocess I/O, independent editors, child fault recovery, ELF loading, argument and syscall limits, live page permissions at maximum allocation, cleanup, interruption, application replacement, persistence, full volume, directory generation rollover, interrupted updates, CRC errors, delayed and failed I/O, CPU variants, serial-only boot, BIOS keyboard and VGA text |
| `python scripts/check-apps.py --cycles 1000` | Repeated edit, syscall, fault, replacement and memory tests, with regular reboots and readback |
| `python scripts/check-apps.py --whpx --cycles 1000` | Host CPU execution through Windows Hypervisor Platform, with QEMU virtual devices |
| `python scripts/check-whp.py` | Direct Windows Hypervisor Platform boot without QEMU, including 100 synthetic IRQ0 events, a ring-3 diagnostic, editor save and cold restart with an in-memory IDE disk |
| `python scripts/check-apps.py --hours 24` | Accelerated guest time in QEMU TCG. The guest handles the PIT interrupts, sleeps, reads and updates a timestamp, checks memory, recovers from a fault and verifies the file at cold boot |

The ROM assumes RAM and legacy device decoding already work. **Never flash it to a PC motherboard.** The separate SeaBIOS test uses 1 MiB and VGA text output. Hypervisor testing exercises CPU instructions on the host. The hypervisor checks use virtual I/O. The direct WHP check supplies timer interrupts at idle and does not measure real clock accuracy.

### Physical board bring-up

No physical target board has been verified. The first candidate needs an i686-compatible CPU, legacy BIOS with extended disk reads, an IDE primary master, PIC, PIT and COM1 or VGA plus a PS/2 keyboard. Firmware may require more than 128 KiB. Use an isolated test machine and dedicated boot media containing the `.img`. Leave personal disks disconnected. Without the exact data disk, the read-only exercises still work.

1. Record the board, CPU, installed memory, BIOS version, IDE model and console. Capture the boot banner over COM1 at 115200 8N1 or view VGA text.
2. Check `disk`, `ls`, `cat readme.txt`, `run hello.elf Hardware` and `run verify.elf`. Expect `Hello Hardware!` and `PASS memory, files and timer`.
3. Check that `uptime` advances and `mem` reports stack use below 2,048 bytes. Verify keyboard input, Ctrl+C and reboot.
4. With a separate compatible scratch slave, save a file with `run note.elf data/check.txt`, shut down after the save completes, cold boot and read it with `cat data/check.txt`. Record actual results independently of emulator results.

The [32 KiB plan](32k-ancient-hardware-plan.md) and [larger-system milestones](milestone-audit.md) document earlier targets.

For historical context, see the [earlier milestone plan](https://github.com/itsskiwee/Aunivra/blob/0028b38b1a1f4c2c47da93573d077510986199bd/implementation/kernel-feature-roadmap.md).
