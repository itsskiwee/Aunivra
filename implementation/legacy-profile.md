# Legacy i686 profile

The separate tiny profile boots through BIOS and runs a 32-bit text kernel.
Its [target specification](../targets/i686-aunivra.json) selects the Pentium III
LLVM CPU model with MMX, SSE, SSE2 and AVX disabled. The intended minimum is
i686/P6 integer instructions, including `CMPXCHG8B`. The profile uses ordinary
32-bit paging and does not require PAE. BIOS, usable RAM and the relevant
legacy devices are required. Physical CPU compatibility remains unverified.

| Environment | Core | Expanded | Evidence |
| --- | --- | --- | --- |
| QEMU `pentium2,-apic` | Boot and timer | Ring 3 and storage | `check-tiny.py` |
| QEMU 32 KiB | Core boot | Not supported | `check-tiny.py` |
| QEMU 112, 128 and 256 KiB | Profile-dependent | Application capacity scales with RAM | `check-tiny.py` |
| Physical i686 PCs | Unverified | Unverified | Hardware test required |

The tiny core provides a serial and VGA text console, timer and reboot. The
expanded profile adds isolated programs, a bounded RAM-sized page pool, legacy
IDE storage, a PC speaker and optional NE2000 networking. The x86-64 system
provides a graphical framebuffer, separate address spaces, a larger syscall
and SDK surface, modern storage and network paths, and the optional `/data`
volume. The two userspace ABIs and executable formats differ.

Build with `.\scripts\build-tiny.ps1` or add `-Expanded` for the expanded
profile. Each build produces its own `.img` and `.rom` in `build/`. The ROM
is for QEMU only. See the [i686 application ABI](application-abi.md) for limits
and the [release builder](release-engineering.md) for packaging.
