# Build, install and recover

## Build from source

Use Windows PowerShell, Python 3.11 or later, Git, Rustup and QEMU. The pinned
Rust version is in [rust-toolchain](../rust-toolchain). The BIOS i686 build also
requires the pinned nightly toolchain with `rust-src`. The Windows setup commands
are in the [README](../README.md). For UEFI tests, set `AUNIVRA_OVMF_CODE` to an
OVMF code image if it is outside the default MSYS2 location. The C test also
requires Clang and an LLVM archive tool.

```powershell
.\scripts\build-hybrid.ps1
.\scripts\run-hybrid.ps1 -Firmware bios
.\scripts\run-hybrid.ps1 -Firmware uefi
```

The build writes `build/aunivra-hybrid.img`. The separate low-memory builds use
`.\scripts\build-tiny.ps1` and `-Expanded`. Run the x86-64 tests with
`python scripts/check-scheduler.py --stress`, `check-persistence.py`,
`check-nvme.py`, `check-virtio.py`, `check-network.py` and
`check-interrupts.py`. Each script builds disposable test images.

## Installation and data

The supported installation path is booting the hybrid image in QEMU. The image
contains an MBR BIOS boot path and an EFI System Partition. Physical installation
has not been validated. Keep backups and verify the target device independently
before writing an image to physical media. Writing an image can erase existing
partitions. The tiny ROM is intended for QEMU and must not be flashed to a board.

An optional `/data` partition can be added with `scripts/pack-hybrid.py
--data-volume`. The release builder creates an image with that partition.
Changes are committed only after a successful filesystem sync. Back up the
stopped VM's image before experiments. Use a copy for recovery tests.

## Recovery

The persistent volume keeps two checksummed snapshots. If the newest slot is
invalid, the kernel can load the previous valid slot. Recent changes may be lost.
If both slots are invalid, preserve the image and inspect it before replacing
anything. Run `python scripts/check-persistence.py` to exercise recovery on
temporary images. This does not establish recovery from physical power loss.

## Boot configuration and recovery

The x86-64 development kernel reads an optional `/AUNIVRA/BOOT.CFG` from the
read-only boot volume. Pack it with `scripts/pack-hybrid.py` using
`--extra-file BOOT.CFG=path/to/BOOT.CFG`. The file is limited to 512 bytes.
For example,

```text
mode=normal
init=/AUNIVRA/SHELL.ELF
```

`mode=recovery` skips the initial user program and opens the kernel shell.
Omit `init` in recovery mode. The default mode is `normal` and the default
program is `/AUNIVRA/INIT.ELF`. Blank lines and lines starting with `#` are
ignored. An invalid configuration or an unavailable initial program opens
the recovery shell. The shell can run a program from the boot volume with
`run /AUNIVRA/NAME.ELF`. Repair the read-only boot volume by rebuilding the
image with the corrected configuration.

Verified boot ignores `BOOT.CFG`, requires the authenticated `INIT.ELF` and
halts if authentication fails. The legacy i686 profile does not read this file.
Run `python scripts/check-boot-config.py` to test BIOS and UEFI behavior.

Run `powershell -ExecutionPolicy Bypass -File scripts/build-minimal.ps1` to
produce `build/aunivra-minimal.img`. Its x86-64 kernel excludes the optional
NVMe, VirtIO block and VirtIO network drivers. The i686 image and userspace
programs retain their normal build configuration. The separate target directory
keeps the default kernel artifacts intact.

Run `python scripts/check-kernel-size.py` to compare the full and minimal
kernel sizes with the recorded compiler-specific baseline. Review changes
before using `--record` to replace the baseline.
