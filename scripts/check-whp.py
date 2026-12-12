"""Exercise the unmodified reset ROM directly on Windows Hypervisor Platform.
This is a CPU smoke test without QEMU. The timer, COM1 and two IDE drives
are simulated inside this process. No physical devices are passed through.
"""
from pathlib import Path
import ctypes as c
import mmap
import platform
import runpy
import struct
import tempfile
import threading

if platform.system() != "Windows" or platform.machine().lower() not in ("amd64", "x86_64") or c.sizeof(c.c_void_p) != 8:
    raise SystemExit("This check needs 64-bit x86 Windows with Windows Hypervisor Platform enabled.")
if not __debug__:
    raise SystemExit("Run without -O to enable test assertions.")

# Windows SDK WinHvPlatformDefs.h, x64 layout.
RAX, RCX, RSI, RDI, RIP = 0, 1, 6, 7, 16
PENDING_INTERRUPT = 0x80000000
EXIT_IO, EXIT_HALT = 2, 8
root = Path(__file__).resolve().parents[1]
whp = c.WinDLL("WinHvPlatform.dll", winmode=0x800)  # System32
u32, u64, ptr = c.c_uint32, c.c_uint64, c.c_void_p
partition = ptr()
pages = []


def call(fn, *args):
    hr = getattr(whp, "WHv" + fn)(*args)
    if hr:
        raise RuntimeError(fn, hex(hr & 0xffffffff))


def memory(address, size, contents=None):
    buf = mmap.mmap(-1, size)
    if contents:
        buf[:] = contents
    pages.append(buf)
    call("MapGpaRange", partition, ptr(c.addressof(c.c_char.from_buffer(buf))),
         u64(address), u64(size), 5 if contents else 7)
    return buf


def aligned(kind):
    # WHV_REGISTER_VALUE is a 16-byte aligned union, even for a single u64.
    buf = c.create_string_buffer(c.sizeof(kind) + 15)
    return kind.from_buffer(buf, -c.addressof(buf) & 15)


def regs(items):
    names = (u32 * len(items))(*items.keys())
    values = aligned(u64 * (2 * len(items)))
    for i, value in enumerate(items.values()):
        values[2 * i] = value
    call("SetVirtualProcessorRegisters", partition, 0, names, len(names), values)


def exercise(ram, master, slave, commands):
    output = bytearray()
    pending = bytearray(commands)
    ctx = aligned(c.c_ubyte * 224)  # WHV_RUN_VP_EXIT_CONTEXT
    status = 0x50
    chunk = None
    disk = master
    ports = {}
    ram_size = iter(b"QEMU" + struct.pack("<Q", len(ram)))
    ticks = 0
    for _ in range(80000):
        call("RunVirtualProcessor", partition, 0, ctx, len(ctx))
        reason = u32.from_buffer(ctx).value
        pc = u64.from_buffer(ctx, 32).value
        length = ctx[10] & 15
        if reason == EXIT_HALT:
            assert u64.from_buffer(ctx, 40).value & 0x200, "halted with interrupts disabled"
            if ticks == 100:
                assert not pending and b"Uptime: 1 seconds" in output, output
                return bytes(output)
            # Deliver one IRQ0 at each idle halt. This checks interrupt handling,
            # not wall-clock calibration. WHP reports the address after HLT.
            regs({PENDING_INTERRUPT: 1 | (32 << 16)})
            ticks += 1
            if ticks == 100:
                pending.extend(b"uptime\r")
            continue
        if reason != EXIT_IO or length == 0:
            raise RuntimeError("unexpected CPU exit", hex(reason), hex(pc), output[-120:])
        # WHV_X64_IO_PORT_ACCESS_CONTEXT, starting at its AccessInfo field.
        flags, port, ax, cx, si, di = struct.unpack_from("<IH6xQQQQ", ctx, 68)
        wr = flags & 1
        value = ax & 255
        update = {RIP: pc + length}
        if flags & 16:  # REP INSW or OUTSW, one sector
            assert port == 0x1f0 and flags & 32 and cx == 256 and status == 0x58
            assert (flags >> 1) & 7 == 2
            addr = si if wr else di
            assert 0 <= addr <= len(ram) - 512
            if wr:
                assert disk is slave and op == 0x30
                disk[lba * 512:(lba + 1) * 512] = ram[addr:addr + 512]
            else:
                assert len(chunk) == 512
                ram[addr:addr + 512] = chunk
            status = 0x50
            update[RCX] = 0
            update[RSI if wr else RDI] = addr + 512
        elif wr:
            ports[port] = value
            if port == 0x3f8 and not (ports.get(0x3fb, 0) & 128):
                output.append(value)
            if port == 0x1f7:
                op = value
                disk = slave if ports[0x1f6] & 16 else master
                lba = ports[0x1f3] | (ports[0x1f4] << 8) | (ports[0x1f5] << 16)
                assert lba * 512 < len(disk)
                status = 0x58
                if op == 0xec:
                    chunk = bytearray(512)
                    struct.pack_into("<H", chunk, 98, 0x200)
                    struct.pack_into("<I", chunk, 120, len(disk) // 512)
                elif op == 0x20:
                    chunk = disk[lba * 512:(lba + 1) * 512]
                elif op == 0xe7:
                    assert disk is slave
                    status = 0x50
                else:
                    assert op == 0x30 and disk is slave
        else:
            if port in (0x1f7, 0x3f6):
                value = status
            elif port == 0x3fd:
                value = 0x60 | int(bool(pending))
            elif port == 0x3f8:
                value = pending.pop(0)
            elif port == 0x511:
                value = next(ram_size)
            elif port == 0x64:
                value = 0
            else:
                raise RuntimeError("unhandled read", hex(port))
            update[RAX] = ax & ~255 | value
        regs(update)
    raise RuntimeError("exit count exceeded")


def boot(profile, kb, data, commands):
    base = root / "build" / ("aunivra-" + profile)
    rom = base.with_suffix(".rom").read_bytes()
    master = base.with_suffix(".img").read_bytes()
    call("CreatePartition", c.byref(partition))
    try:
        call("SetPartitionProperty", partition, 0x1fff, c.byref(u32(1)), 4)  # one vCPU
        call("SetupPartition", partition)
        ram = memory(0, kb * 1024)
        for address in (0xf0000, 0xffff0000):
            memory(address, 65536, rom)
        call("CreateVirtualProcessor", partition, 0, 0)
        watchdog = threading.Timer(20, lambda: whp.WHvCancelRunVirtualProcessor(partition, 0, 0))
        watchdog.start()
        try:
            result = exercise(ram, master, data, commands)
            assert not any(ram[:0x1000]) and not any(ram[0x7e00:])
            assert b"AUNIVRA i686" in result, result
            print(f"PASS {profile} at {kb} KiB, IRQ0 and memory cleanup")
            return result
        finally:
            watchdog.cancel()
            watchdog.join()
            call("DeleteVirtualProcessor", partition, 0)
    finally:
        call("DeletePartition", partition)
        for page in pages:
            page.close()
        pages.clear()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        scratch = Path(tmp) / "scratch.img"
        runpy.run_path(str(root / "scripts/init-data.py"))["create"](scratch)
        data = bytearray(scratch.read_bytes())
    assert b"stack high water" in boot("tiny", 32, data, b"help\rmem\r")
    out = boot("expanded", 128, data, b"disk\rls\rrun verify.elf\rrun hello.elf Native CPU\r"
               b"run note.elf data/test\rIndependent boot\rmem\r")
    assert b"PASS memory, files and timer" in out, out
    assert b"Hello Native CPU!" in out and b"Saved: Independent boot" in out, out
    assert b"\r\nIndependent boot\r\n" in boot("expanded", 128, data, b"cat data/test\r")
    print("PASS direct WHP application, editor and cold restart")
