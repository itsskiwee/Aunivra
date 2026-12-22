# Aunivra

See the [master development checklist](implementation/master-development-checklist.md)
and [verification evidence](implementation/checklist-evidence.md) for the status
of the full system and its remaining acceptance requirements.

A text-only i686 kernel in Rust and x86 assembly for **128 KiB of total guest RAM**. The expanded build runs as many isolated applications as usable RAM allows with preemptive multitasking. Programs can use the keyboard, terminal, clock, files and up to 32 KiB of writable data. The kernel has no GUI or kernel heap.

## Try it on Windows

From the repository root in PowerShell, with the [toolchains below](#setup) installed, run

```powershell
.\scripts\build.ps1
.\scripts\run-tiny.ps1 -Expanded
```

At the `>` prompt, try

```text
help
mem
disk
ls
run hello.elf Blue Moon
run verify.elf
run note.elf data/work.txt
```

Type a line and press **Enter** to save. Open the same file again to see its current contents and replace them. An empty line saves an empty file. **Ctrl+C** cancels input or stops a running application. Try `cat data/work.txt`, `ls data` and `reboot`. The file survives a restart and a rebuild. Press **Ctrl+A**, then **X** to quit QEMU.

The runner creates `local/aunivra-data.img` on first use. This is a separate 128 KiB disk file. Back it up while QEMU is stopped. Use `-TemporaryData` to discard changes made in a session. The boot disk stays read-only to the kernel. The data disk supports 12 files of up to 4,096 bytes each.

To start writing your OS, see the [application guide and syscall reference](implementation/application-abi.md). Drop a Rust file into `crates/tiny-abi/src/bin/` and rebuild. An optional `init` feature launches your own `init.elf` at boot.

## Try multitasking

Run `run desk.elf` at the guest prompt. This userspace manager opens three live text editors for `data/1.txt`, `data/2.txt` and `data/3.txt`. Type a draft in each and use **Tab** to switch without saving. **Enter** saves and closes the focused editor. **Esc** discards that draft, **Ctrl+N** opens another editor, reusing vacancies first and **Ctrl+C** exits the group. Closing the final editor returns to the shell. The overview shows a short preview on each switch. Only the focused editor gets keystrokes.

The [manager](crates/tiny-abi/src/bin/desk.rs) handles presentation and focus. The scheduler keeps each task's registers, address space and wait state independent. A graphical compositor, mouse routing and pixel surfaces are outside this text build.

Use `.\scripts\run-tiny.ps1 -Expanded -MemorySize 256K` to give programs more RAM. The same ROM ran 5 editors at 128 KiB, 16 at 256 KiB and 131 at 2 MiB, plus the manager in each case. The disk still holds 12 files. Use `mem` to see total application pages.

## Footprint at 128 KiB

| Profile | Kernel with zero fill | Boot RAM reserved | Maximum RAM reserved | Highest address used in RAM |
| --- | ---: | ---: | ---: | ---: |
| Core | 3,544 B | 6 KiB | 6 KiB | `0x7dff` |
| Programs and storage | 18,124 B | 20.5 KiB | 112.5 KiB | `0x1ffff` |
| Expanded | 22,746 B | 25 KiB | 117 KiB | `0x1ffff` |

The totals include sector padding, a 2 KiB kernel stack and the 512-byte loader with its descriptor table. The expanded maximum includes page tables and the entire shared pool of application pages. The [physical memory map](implementation/kernel-feature-roadmap.md) scales with detected RAM. All profiles default to 128 KiB. The core also boots with 32 KiB. Use `mem` to inspect the running build and its observed stack use.

The **core** provides COM1, PS/2, timer interrupts, idle, fault reporting, reboot and a command prompt. Omit `-Expanded` to run it. The **expanded** build adds IDE storage, ring-3 programs, a PC speaker and opt-in ISA NE2000 echo services. No networking starts until `net`.

## Setup

Install rustup, Python 3.10+ and QEMU with `qemu-system-i386.exe` on PATH or under `C:\msys64\ucrt64\bin`. Then install the pinned toolchains.

```powershell
rustup toolchain install 1.99.0-x86_64-pc-windows-gnu --profile minimal --target x86_64-unknown-none
rustup toolchain install nightly-2026-11-17-x86_64-pc-windows-gnu --profile minimal --component rust-src
```

## Build and verify

```powershell
.\scripts\build.ps1
python scripts/check-tiny.py
python scripts/check-apps.py
```

Use `python scripts/check-apps.py --cycles 1000` for repeated saves, faults, launches and reboots. Use `--hours 24` for 24 hours of accelerated guest time. The tests use temporary disk images. With Windows Hypervisor Platform and `qemu-system-x86_64.exe` available, add `-Whpx` to the expanded runner or `--whpx` to the application tests to exercise the host CPU with virtual devices. On 64-bit x86 Windows, `python scripts/check-whp.py` boots the release ROMs directly through Windows Hypervisor Platform without QEMU. That check simulates COM1, IDE and timer events in the test process.

Each build produces a pair of 64 KiB files in `build/`. The `.rom` starts at the CPU reset vector and uses a serial terminal. The `.img` supplies the IDE volume and can also boot via BIOS extended disk reads and VGA text mode. The 128 KiB result uses the QEMU reset ROM. The separate SeaBIOS test uses 1 MiB. Physical PC bring-up remains unverified. **Do not flash the QEMU ROM onto a motherboard.** It assumes initialized RAM and working device decoding.

For a smaller build with just applications and storage, or to add a file to the read-only volume, run

```powershell
.\scripts\build-tiny.ps1 -Features programs -Files LICENSE-MIT
.\scripts\run-tiny.ps1 -Expanded
```

Feature builds write the expanded pair. Use `.\scripts\build-tiny.ps1` for just the core and `.\scripts\build.ps1` to restore both standard images.

## Larger systems

The earlier BIOS and UEFI implementations remain separate. They render terminal text using a framebuffer and require MiB of RAM. Use `.\scripts\build-hybrid.ps1` for the combined disk, `.\scripts\build-bios.ps1` for BIOS or `.\scripts\build.ps1 -Full` for the x86-64 kernel and UEFI loader. The [earlier design record](implementation/README.md) covers those architectures.

The [x86-64 system goals](implementation/x86-64-system-goals.md) record the
general-purpose capability target, hardware compatibility plan and implementation
order. The [phase status](implementation/phase-status.md) tracks the current
implementation and verification gaps. The [x86-64 ABI reference](implementation/x86-64-abi.md)
describes userspace support. The low-memory i686 build remains a separate profile.

The x86-64 kernel supports preemptive processes and threads, demand paging,
copy-on-write fork, a Rust SDK, a freestanding C library, a RAM filesystem and
an optional persistent data volume. Loopback sockets support UDP, ICMP and a
limited TCP state machine. The [x86-64 ABI reference](implementation/x86-64-abi.md)
documents the interfaces and current limits.

Run the x86-64 integration checks in PowerShell with

```powershell
python scripts/check-scheduler.py --stress
python scripts/check-persistence.py
python scripts/check-nvme.py
python scripts/check-libc.py
python scripts/check-reproducible.py
```

The checks build disposable QEMU images. The persistent-volume test verifies
restart and recovery from a damaged slot. To include the optional data partition
in another hybrid image, pass `--data-volume` to `scripts/pack-hybrid.py`.
Changes under `/data` are committed by an explicit sync call.
The NVMe test uses a disposable UEFI disk. The reproducibility check compares
clean x86-64 kernel and UEFI loader builds. For timing comparisons, use
`scripts/check-performance.py` with a locally recorded baseline.

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
