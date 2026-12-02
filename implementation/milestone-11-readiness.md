# Milestone 11: user processes and files

Status: implemented and verified for x86-64 BIOS and UEFI QEMU. The i686 BIOS
kernel continues to boot, but does not launch user processes. Physical hardware
and OVMF operation below the tested 64 MiB are unverified.

## Dependencies

- No new Cargo dependencies were added. The kernel uses the existing boot
  protocol and x86 I/O crates; the `uefi` crate remains confined to the UEFI
  loader.
- The process uses the existing physical page allocator, paging root, IDT,
  emergency stack/TSS, serial output and framebuffer console.
- The x86-64 kernel uses a discovered AHCI controller with DMA when available,
  falling back to primary-master ATA LBA28 PIO. The i686 kernel uses ATA PIO.
  UEFI stages the launch ELF through its firmware filesystem before
  `ExitBootServices`; the kernel uses AHCI for later runtime reads. The MBR
  partition type is `0xEF`. Both paths select `AUNIVRA/INIT.ELF`.
- The user ELF file is capped at 64 KiB. UEFI copies it into pages tagged for
  reclamation; BIOS reads it into a bounded kernel buffer. Disk access occurs
  before interrupts are enabled. There is no writable filesystem, general
  block API, scheduler, preemption, or multiple-process support.

## Process and syscall contract

- The x86-64 process gets a distinct page-table root. Only supervisor kernel
  mappings are shared. User load segments and one user stack are separately
  mapped and tracked along with all owned page-table pages; failed setup rolls
  back, and exit/fault frees process memory.
- ELF64 ET_EXEC is accepted only for x86-64 little-endian images with valid
  bounded headers, non-overlapping load segments, checked sizes/arithmetic,
  valid alignment and user-range addresses, readable segments, no W+X
  segments, and an entry point inside an executable segment.
- Ring 3 uses dedicated GDT selectors, a TSS kernel stack, and an interrupt
  gate at vector `0x80`. Syscall number is in `rax`: `0` exits with status in
  `rdi`; `1` writes `rsi` bytes at the user address in `rdi` (maximum 1024
  bytes); `2` polls one input event and copies the fixed-width
  `aunivra_boot_protocol::InputEvent` record to a writable user address in
  `rdi`. Return values for syscall 2 are 0 (event), 1 (empty), 2 (no input
  devices), 3 (input error), or `u64::MAX` (invalid output range). Unknown
  syscalls return `u64::MAX`. User pointers are checked against mapped process
  ranges before access.
- Syscalls `3` and `4` list a directory or read a file using path address/length
  in `rdi`/`rsi` and output address/capacity in `rdx`/`rcx` (maximum output
  2 KiB); `5` checks whether a path names a directory (`0` yes, `1` no,
  `u64::MAX` error); `6` clears the console and `7` backspaces. The
  `aunivra-user-shell` ELF uses these calls for `help`, `pwd`, `ls`, `cd`,
  `cat`, `run`, `echo`, `clear`, `version` and `exit`. Syscall `8` runs one
  bounded child ELF while preserving the parent shell context and resumes the
  shell after exit, fault or Ctrl+C; recursive child launches are rejected.
- User exceptions, including divide and supervisor-page access faults, report
  the fault and terminate only the process. The kernel resumes its main loop.
  Kernel exceptions remain fatal. With NX supported, non-executable user
  mappings are marked NX; if the CPU lacks NX, hardware cannot enforce that
  property, though ELF W^X and read-only code are still enforced.

## Verification

`python scripts/check-user-process.py` passed with QEMU TCG on SeaBIOS x86-64
(`max`, 32 MiB) and OVMF UEFI (128 MiB). It verifies syscall output and exit,
fault recovery, attempted supervisor access, writes to read-only code, invalid
and truncated ELF files, oversized files, and the missing BIOS file case. The
suite also confirms that all process-owned pages are reclaimed after exit or
fault. UEFI missing-file behavior follows its firmware handoff and kernel
fallback; the negative missing-file fixture is BIOS-only. A separate OVMF
smoke check at 64 MiB reached the graphical shell; at 32 MiB the serial log
remained empty, leaving the failure stage unknown.

At the post-boot allocation checkpoint, the process owns 36 KiB on BIOS
x86-64 and 40 KiB on UEFI, including its image, user/kernel stacks, and page
tables. `USER_MEMORY_RECLAIMED` confirms that this allocation returns to the
pre-process baseline after every tested exit/fault path.

Current release artifacts are 208,480 bytes for the x86-64 kernel ELF,
191,376 bytes for its BIOS flat payload, 60,152 bytes for the i686 kernel,
40,448 bytes for the UEFI loader, 4,244 bytes for `INIT.ELF`, and 15,728,640
bytes for the hybrid disk image.

The M8–M10 regressions are run with `python scripts/check-boot.py`,
`python scripts/check-allocator.py`, and `python scripts/check-graphics.py`,
plus the build fixtures documented in `implementation/README.md`. `cargo fmt
--all -- --check`, `cargo check --workspace --release`, and the release build
passed during implementation. See [the milestone audit](milestone-audit.md)
for the final test results and artifact details.

## Limits

This is one cooperative process, started after kernel device initialization;
there is no process scheduler or user-level shell. BIOS file reads assume the
primary master is the boot disk, as in the tested image configuration. The
The parser supports FAT16 and FAT32. `python scripts/check-shell.py` exercises
BIOS reads, malformed chains, shell commands and app launch on the release
FAT16 image and a generated FAT32 image. UEFI runtime reads pass through AHCI
on both formats. Physical machines, unusual FAT media, alternate ATA devices,
UEFI missing-file diagnostics, and CPUs without NX have not been exercised on
hardware.
