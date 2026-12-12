"""Exercise ring 3 and persistent storage on scratch images at 128 KiB."""
import argparse
import io
from pathlib import Path
import re
import runpy
import struct
import tarfile
import tempfile
import time
from zlib import crc32

HERE = Path(__file__).resolve().parent
VM = runpy.run_path(str(HERE / "check-tiny.py"))
BUILD, DISK = VM["BUILD"], VM["DISK"]
receive, machine = VM["receive"], VM["machine"]
create = runpy.run_path(str(HERE / "init-data.py"))["create"]


def elf(code, text_size=None):
    # Minimal static i386 ELF with just the RX segment.
    header = struct.pack("<16sHHIIIIIHHHHHH", b"\x7fELF\1\1\1", 2, 3, 1, 0xc000,
                         52, 0, 0, 52, 32, 1, 0, 0, 0)
    ph = struct.pack("<8I", 1, 84, 0xc000, 0xc000, len(code), text_size or len(code), 5, 1)
    return header + ph + code


def call(nr, a=0, b=0, c=0, d=0):
    return struct.pack("<BIBIBIBIBI", 0xb8, nr, 0xb9, a, 0xba, b, 0xbf, c, 0xbb, d) + b"\xcd\x30"


def expect(nr, result, *args):
    # A mismatch raises #UD, a correct syscall lets the check continue.
    return call(nr, *args) + b"\x3d" + struct.pack("<i", result) + b"\x74\x02\x0f\x0b"


def fixtures(path):
    command = b"hello.elf Replaced"
    path_addr = 0xc400
    stack = 0x19000
    test = b"".join([
        expect(999, -9),                         # unknown call
        expect(1, -2, 0x1000, 1),               # supervisor memory
        expect(1, -2, 0xffffffff, 2),           # wrapping range
        expect(1, -2, 0x1afff, 2),              # crosses stack end
        expect(1, -2, 0x10000, 1),              # unmapped data
        expect(1, -7, stack, 4097),             # excessive length
        expect(3, -2, path_addr, 10, 0xc000, 512),  # copy into read-only text
        expect(3, -7, path_addr, 10, stack, 2),
        expect(4, -6, path_addr, 10, stack, 0),  # immutable archive
        expect(4, -2, path_addr+10, 9, 0xffffffff, 4),
        expect(6, -2, 0, 0, 0x9000, 512),       # page directory
        expect(7, 0x10000, 8),
        expect(7, -5, 9),
        expect(7, 0x10000, 0),
        expect(1, -2, 0x10000, 1),              # after shrinking
        expect(2, 0, 0),                         # nonblocking read
        expect(9, -1, 0xffffffff),
        expect(10, -2, 0x1000, 12),
        call(0, 42),
    ])
    assert len(test) <= 1024
    # Copy a real executable through user memory into a new file. The buffer
    # spans two stack pages. Exercise LIST, REMOVE and EXEC from ring 3 too.
    with tarfile.open(fileobj=io.BytesIO(DISK.read_bytes()[49*512:])) as tar:
        size = tar.getmember("hello.elf").size
    src, dst, buf = 0xc200, 0xc209, 0x19ff0
    copy = b"".join([
        expect(3, size, src, 9, buf, 4096),
        expect(4, size, dst, 13, buf, size),
        expect(6, -7, dst, 4, buf, 1),
        expect(6, 9, dst, 4, buf, 9),
        expect(5, 0, dst, 13),
        expect(5, -3, dst, 13),
        expect(10, -3, dst, 13),
        expect(3, size, src, 9, buf, 4096),
        expect(4, size, dst, 13, buf, size),
        call(10, dst, 20), b"\x0f\x0b",
    ])
    assert len(copy) <= 512
    # Fill all 8 data pages with 0x55 and wait for input with 4 text pages.
    fill = (expect(7, 0x10000, 8) + bytes.fromhex(
        "bf00000100 b900200000 b855555555 f3ab") + call(1, 0xc080, 5) + call(2, 1))
    assert len(fill) <= 128
    # A CPU-bound child never yields. The parent must still be able to
    # manage a sleeping sibling, an output writer and a faulting replacement.
    loop, sleep, hello, fault = 0xc300, 0xc308, 0xc311, 0xc31a
    multi = b"".join([
        expect(11, 1, loop, 8), expect(11, 2, sleep, 9), expect(11, 3, hello, 9),
        expect(11, 4, sleep, 9), expect(14, 0, 4), expect(14, 0, 2), expect(11, 2, fault, 9),
        expect(9, 0, 3), expect(13, -3, 2), expect(14, 0, 1), expect(13, -2, 3, 0, 0x1000, 2),
        expect(13, 2, 3, 0, stack, 2), expect(13, 3, 3, 0, stack+2, 64),
        expect(13, 2, 3, 0, stack+5, 64), expect(13, -3, 3),
        expect(1, 7, stack, 7), expect(11, 1, loop, 8), call(0, 33),
    ])
    assert len(multi) <= 768
    entries = {
        "multi.elf": elf(multi.ljust(768, b"\0") + b"loop.elfsleep.elfhello.elffault.elf"),
        "full.elf": elf(fill.ljust(128, b"\0") + b"live\n", 16384),
        "copy.elf": elf(copy.ljust(512, b"\0") + b"hello.elfdata/copy.elf Copied"),
        "check.elf": elf(test.ljust(1024, b"\0") + b"readme.txtdata/test"),
        "jump.elf": elf((call(10, 0xc020, len(command)) + b"\x0f\x0b").ljust(32, b"\0") + command),
        "loop.elf": elf(b"\xeb\xfe"),
        "fault.elf": elf(b"\x0f\x0b"),
        "priv.elf": elf(b"\xfa"),                      # CLI
        "port.elf": elf(b"\xe4\x60"),                  # IN AL,0x60
        "ro.elf": elf(bytes.fromhex("c60500c0000000")), # write to text
        "guard.elf": elf(bytes.fromhex("bc0090010050")), # push into guard
        "super.elf": elf(bytes.fromhex("a100100000")),
        "sleep.elf": elf(call(9, 60000) + call(0)),
        "exec.elf": elf(call(10, 0xc020, 8).ljust(32, b"\0") + b"exec.elf"),
        "pages.elf": elf(call(7, 1) + call(7, 0) + bytes.fromhex("a100000100")),
        "short.elf": elf(b"\x90")[:70],
        "empty.elf": b"",
    }
    for field, value in ((24, 0x1000), (56, 0xffffffef), (60, 0x1000),
                         (72, 0x5000), (76, 7), (80, 3)):
        bad = bytearray(elf(call(0)))
        struct.pack_into("<I", bad, field, value)
        entries[f"bad{field}.elf"] = bad

    image = bytearray(DISK.read_bytes())
    archive = io.BytesIO(image[49*512:])
    with tarfile.open(fileobj=archive, mode="a", format=tarfile.USTAR_FORMAT) as tar:
        for key, payload in entries.items():
            info = tarfile.TarInfo(key)
            info.size = len(payload)
            tar.addfile(info, io.BytesIO(payload))
    # tarfile rounds up to 10 KiB records. Only the two zero terminators matter.
    assert tar.offset <= len(image)-49*512
    image[49*512:] = archive.getvalue()[:len(image)-49*512]
    path.write_bytes(image)


def note(serial, name=b"data/note.txt"):
    serial.sendall(b"run note.elf " + name + b"\r")
    return receive(serial, b"cancels)> ")


def clean(mon, root):
    VM["check_ram"](mon, root, 128, True)


def stack(cmd):
    result = cmd(b"mem", b"high water")
    used = int(re.search(rb"water: (\d+)/2048", result)[1])
    assert 0 < used < 1536, result
    return used


def live_memory(root, serial, mon):
    serial.sendall(b"run full.elf\r")
    receive(serial, b"live\r\n")
    path = root / "live.bin"
    assert not mon(f'pmemsave 0 131072 "{path.as_posix()}"')
    ram = path.read_bytes()
    assert ram[0x10000:0x18000] == b"\x55" * 32768
    assert not any(ram[0x18000:0x19000]) and not any(ram[0x1b000:0x1f000])
    # Ignore CPU-maintained accessed and dirty bits. Every other page is absent.
    assert struct.unpack_from("<I", ram, 0x9000)[0] & 0xfffff007 == 0xa007
    assert not any(ram[0x9004:0xa000])
    for page, entry in enumerate(struct.unpack_from("<1024I", ram, 0xa000)):
        flags = (3 if 1 <= page < 8 else 5 if 12 <= page < 16
                 else 7 if 16 <= page < 24 or page in (25, 26) else 0)
        expected = page * 4096 + flags if flags else 0
        assert entry & 0xfffff007 == expected, (page, entry, expected)
    serial.sendall(b"\x03")
    assert b"^C" in receive(serial)
    clean(mon, root)
    print("PASS maximum live app, page permissions, guard and cleanup", flush=True)


def scaling(root, whpx):
    """The identical ROM must admit more concurrent editors with more RAM."""
    data = root / "scaling.img"
    create(data)
    previous = 0
    for ram in (112, 128, 256):
        with machine(ram=ram, disk=DISK, data=data, whpx=whpx) as (cmd, serial, mon, _):
            prompt = b"New file\r\nText (Enter saves, Ctrl+C cancels)> "
            serial.sendall(b"run desk.elf\r")
            receive(serial, prompt)
            serial.sendall(b"draft")
            receive(serial, b"draft")
            count = 3
            while True:
                serial.sendall(b"\x0e")
                out = b""
                while not out.endswith((prompt, b"No room for another editor\r\n")):
                    part = serial.recv(4096)
                    assert part, out
                    out += part
                if not out.endswith(prompt):
                    break
                count += 1
                assert b"Editing data/%d.txt" % count in out, out
                assert count < ram // 12
            assert count > previous and count >= 4
            previous = count
            # Release one slot under pressure, recover the original draft,
            # then reuse the exact same ID without restarting the owner.
            serial.sendall(b"\x1b")
            receive(serial, prompt+b"draft")
            serial.sendall(b"\x0e")
            assert b"Editing data/%d.txt" % count in receive(serial, prompt)
            serial.sendall(b"\x03")
            receive(serial, b"^C\r\n> ")
            VM["check_ram"](mon, root, ram, True)
            cmd(b"run verify.elf", b"PASS")
            print(f"PASS {ram} KiB: manager + {count} editors, exhaustion and reuse", flush=True)


def multitask(root, boot, whpx):
    data = root / "windows.img"
    create(data)
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, serial, mon, _):
        for _ in range(5):
            out = cmd(b"run multi.elf", b"Hello!\r\nexit status 33")
            assert out.count(b"fault vector 6") == 1, out
            clean(mon, root)
        def send(keys, tail):
            serial.sendall(keys)
            return receive(serial, tail)
        prompt = b"New file\r\nText (Enter saves, Ctrl+C cancels)> "
        send(b"run desk.elf\r", prompt)
        for i, line in enumerate((b"Red", b"Green", b"Blue")):
            send(line, line)
            out = send(b"\t", prompt if i < 2 else prompt+b"Red")
            assert b"Editing data/%d.txt" % ((i+1)%3+1) in out
        assert b"Saved: Red" in send(b"\r", prompt+b"Green")
        send(b"\x0e", prompt.replace(b"New file", b"Current: Red"))
        send(b"Unsaved", b"Unsaved")
        send(b"\x1b", prompt+b"Green")
        assert b"Saved: Green" in send(b"\r", prompt+b"Blue")
        cmd(b"", b"Saved: Blue")
        clean(mon, root)
        send(b"run desk.elf\r", prompt.replace(b"New file", b"Current: Red"))
        send(b"lost\x03", b"^C\r\n> ")
        clean(mon, root)
        print("PASS preemption, three live editors, focus, reopen, close, cleanup, stack",
              stack(cmd), flush=True)
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, *_):
        for i, line in enumerate((b"Red", b"Green", b"Blue"), 1):
            cmd(b"cat data/%d.txt" % i, b"\r\n"+line+b"\r\n")


def applications(root, boot, data, whpx):
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, serial, mon, _):
        cmd(b"disk", b"data/ ready")
        live_memory(root, serial, mon)
        cmd(b"run verify.elf", b"PASS memory, files and timer")
        cmd(b"run hello.elf a b c d e f g h i j k", b"Hello a b c d e f g h i j k!")
        cmd(b"run hello.elf a b c d e f g h i j k l", b"too large")
        cmd(b"run jump.elf", b"Hello Replaced!")
        cmd(b"run check.elf", b"exit status 42")
        cmd(b"cat data/test", b"file not found")
        cmd(b"run copy.elf", b"Hello Copied!")
        cmd(b"run data/copy.elf Again", b"Hello Again!")
        cmd(b"rm data/copy.elf", b"removed")
        for program, vector in (("priv", 13), ("port", 13), ("fault", 6), ("super", 14),
                                ("ro", 14), ("guard", 14), ("pages", 14)):
            cmd(f"run {program}.elf".encode(), f"fault vector {vector}".encode())
            clean(mon, root)
            cmd(b"run verify.elf", b"PASS memory")
        for invalid in ("empty", "short", "bad24", "bad56", "bad60", "bad72", "bad76", "bad80"):
            cmd(f"run {invalid}.elf".encode(), b"invalid name or program")
            clean(mon, root)

        for program in (b"loop", b"sleep", b"exec"):
            serial.sendall(b"run " + program + b".elf\r")
            time.sleep(1.2 if program == b"loop" else .15)
            serial.sendall(b"\x03")
            out = receive(serial)
            assert b"^C" in out and b"fault" not in out and b"timeout" not in out, out
            cmd(b"run hello.elf recovered", b"Hello recovered!")
            clean(mon, root)

        cmd(b"save data/test original", b"saved")
        serial.sendall(b"run loop.elf\r" + b"x"*33 + b"rm data/test\r")
        out = receive(serial)
        assert b"input queue full" in out and b"removed" not in out, out
        cmd(b"cat data/test", b"\r\noriginal\r\n")
        cmd(b"rm data/test", b"removed")
        clean(mon, root)

        assert b"New file" in note(serial)
        time.sleep(1.2)
        cmd(b"Keep iX\x08t", b"Saved: Keep it")
        assert b"Current: Keep it" in note(serial)
        serial.sendall(b"discard me\x03")
        assert b"^C" in receive(serial)
        cmd(b"cat data/note.txt", b"\r\nKeep it\r\n")
        assert b"New file" in note(serial, b"data/keyboard")
        for key in ("shift-k", "b", "d", "ret"):
            mon(f"sendkey {key} 20")
            time.sleep(.08)
        response = receive(serial)
        assert b"Saved: Kbd" in response, response
        serial.sendall(b"run loop.elf\r")
        time.sleep(.15)
        mon("sendkey ctrl-c 40")
        assert b"^C" in receive(serial)
        cmd(b"reboot", b"AUNIVRA i686")
        cmd(b"cat data/keyboard", b"\r\nKbd\r\n")
        clean(mon, root)
    print("PASS ELF, arguments, memory, syscall errors, faults, input and cancellation", flush=True)


def persistence(root, boot, data, whpx):
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, serial, mon, _):
        assert b"Current: Keep it" in note(serial)
        cmd(b"Updated", b"Saved: Updated")
        cmd(b"save readme.txt test", b"read-only")
        cmd(b"rm hello.elf", b"read-only")
        cmd(b"save data/../bad bad", b"invalid name")
        cmd(b"save data/"+b"x"*33, b"invalid name")
        cmd(b"save data/"+b"x"*32 + b" OK", b"saved")
        cmd(b"cat data/"+b"X"*32, b"\r\nOK\r\n")
        cmd(b"rm data/keyboard", b"removed")
        for i in range(10):
            cmd(f"save data/f{i} value{i}".encode(), b"saved")
        cmd(b"save data/overflow no", b"volume full")
        cmd(b"save data/f0 replacement", b"saved")
        cmd(b"rm data/f0", b"removed")
        cmd(b"save data/new old", b"saved")
        cmd(b"ls data", b"new\r\n")
        print("PASS cold restart, capacity and slot reuse, stack", stack(cmd), flush=True)

    prev = data.read_bytes()
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, *_):
        cmd(b"save data/new latest", b"saved")
        cmd(b"cat data/new", b"\r\nlatest\r\n")
    latest = bytearray(data.read_bytes())
    # Model an interrupted directory commit. The inactive bank was written
    # but the checksum of the new directory is invalid.
    active = next(i for i in (0, 512) if latest[i:i+512] != prev[i:i+512])
    latest[active+508:active+512] = prev[active+508:active+512]
    data.write_bytes(latest)
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, *_):
        cmd(b"cat data/new", b"\r\nold\r\n")
        cmd(b"cat data/note.txt", b"\r\nUpdated\r\n")
        cmd(b"save data/new recovered", b"saved")
    good = data.read_bytes()
    broken = bytearray(good)
    broken[broken.index(b"recovered", 1024)] ^= 32
    data.write_bytes(broken)
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, *_):
        cmd(b"cat data/new", b"invalid volume")
        cmd(b"cat data/note.txt", b"\r\nUpdated\r\n")
    for corrupt in ("header", "slot", "size"):
        bad = bytearray(good)
        if corrupt == "size":
            bad.extend(bytes(512))
        else:
            for i in (0, 512):
                if corrupt == "header":
                    bad[i] ^= 1
                else:
                    bad[i+28+34] = 2   # invalid bank, even with correct directory CRC
                    struct.pack_into("<I", bad, i+508, crc32(bad[i:i+508]))
        data.write_bytes(bad)
        with machine(disk=boot, data=data, whpx=whpx) as (cmd, *_):
            cmd(b"save data/new bad", b"invalid volume")
            cmd(b"run verify.elf", b"PASS memory")
        assert data.read_bytes() == bad
    # Advance a valid pair through 0xffffffff -> 0 and select the new copy.
    near_wrap = bytearray(good)
    for i in (0, 512):
        struct.pack_into("<I", near_wrap, i + 8, 0xfffffffe + i // 512)
        struct.pack_into("<I", near_wrap, i + 508, crc32(near_wrap[i:i+508]))
    data.write_bytes(near_wrap)
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, *_):
        cmd(b"save data/new wrapped", b"saved")
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, *_):
        cmd(b"cat data/new", b"\r\nwrapped\r\n")
    print("PASS torn commit, bad data CRC, invalid geometry, metadata and generation wrap", flush=True)


def file_limits(root, boot, whpx):
    data = root/"limits.img"
    create(data)
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, serial, mon, _):
        serial.settimeout(20)
        for length in (0, 65, 511, 512, 513, 4096, 4097):
            note(serial, b"data/size")
            payload = (b"Abcdefghijklmnopqrstuvwxyz0123456789!"*120)[:length]
            if length <= 4096:
                out = cmd(payload, b"Saved: ")
                assert out == payload + b"\r\nSaved: " + payload + b"\r\n> "
                current = payload
            else:
                cmd(payload, b"Could not edit")
            cmd(b"cat data/size", b"\r\n"+current+b"\r\n")
        clean(mon, root)
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, *_):
        cmd(b"cat data/size", b"\r\n"+current+b"\r\n")
    assert current in data.read_bytes()
    print("PASS 0-4096 byte saves, exact readback and overlong input", flush=True)


def disk_errors(root, boot):
    data = root/"errors.img"
    create(data)
    with machine(disk=boot, data=data) as (cmd, *_):
        cmd(b"save data/f old", b"saved")
    before = data.read_bytes()
    # The next commit writes the other bank at LBA 2 and its directory at 1.
    for fault in (dict(event="write_aio", sector=2), dict(event="write_aio", sector=1),
                  dict(event="read_aio", sector=1), dict(event="flush_to_disk")):
        data.write_bytes(before)
        with machine(disk=boot, data=data, fault=fault) as (cmd, *_):
            cmd(b"save data/f new", b"I/O error")
            cmd(b"cat data/f", b"\r\nold\r\n")
        with machine(disk=boot, data=data) as (cmd, *_):
            cmd(b"cat data/f", b"\r\nold\r\n")
            cmd(b"save data/f again", b"saved")
    with machine(disk=boot, data=data, slow_data=True) as (cmd, *_):
        cmd(b"save data/f slow", b"saved")
        cmd(b"save data/f still correct", b"saved")
    with machine(disk=boot, data=data) as (cmd, *_):
        cmd(b"cat data/f", b"\r\nstill correct\r\n")
    print("PASS delayed I/O and injected read, write and flush failures", flush=True)


def platforms(root, whpx):
    data = root / "platform.img"
    create(data)
    if not whpx:
        for config in (dict(cpu="pentium3,-apic"), dict(cpu="max,-apic"),
                       dict(board="pc,i8042=off,hpet=off"), dict(ram=112)):
            with machine(disk=DISK, data=data, **config) as (cmd, *_):
                cmd(b"run verify.elf", b"PASS memory")
                cmd(b"save data/rom works", b"saved")
                cmd(b"cat data/rom", b"\r\nworks\r\n")
                if "board" in config:
                    cmd(b"reboot", b"reboot unavailable")
        print("PASS CPU variants, serial-only PC and 112 KiB boot", flush=True)

    # SeaBIOS initializes VGA text memory. Type the whole command via PS/2,
    # then compare the visible output with the serial terminal.
    with machine(None, DISK, 1024, data=data, whpx=whpx, cpu="pentium2") as (cmd, serial, mon, _):
        def type_keys(keys):
            for key in keys.split():
                assert not mon(f"sendkey {key} 20")
                time.sleep(.07)

        cmd(b"run verify.elf", b"PASS memory")
        type_keys("r u n spc n o t e dot e l f ret")
        receive(serial, b"cancels)> ")
        type_keys("shift-k b d shift-semicolon equal shift-1 ret")
        response = receive(serial)
        assert b"Saved: Kbd:=!" in response, response
        cmd(b"cat data/note.txt", b"\r\nKbd:=!\r\n")
        vga = root / "vga.bin"
        assert not mon(f'pmemsave 0xb8000 4000 "{vga.as_posix()}"')
        text = vga.read_bytes()[::2]
        assert b"PASS memory" in text and b"Saved: Kbd:=!" in text, text
    with machine(disk=DISK, data=data, whpx=whpx) as (cmd, *_):
        cmd(b"cat data/note.txt", b"\r\nKbd:=!\r\n")
    print("PASS 1 MiB BIOS, PS/2, VGA text and persistent data on 128 KiB ROM", flush=True)


def soak(root, boot, data, whpx, cycles):
    with machine(disk=boot, data=data, whpx=whpx) as (cmd, serial, mon, _):
        high = 0
        for i in range(cycles):
            text = f"round {i}".encode()
            note(serial, b"data/new")
            cmd(text, b"Saved: "+text)
            cmd(b"run check.elf", b"exit status 42")
            cmd(b"run fault.elf", b"fault vector 6")
            cmd(b"run jump.elf", b"Hello Replaced!")
            cmd(b"run verify.elf", b"PASS memory")
            if i % 50 == 0 or i == cycles-1:
                high = max(high, stack(cmd))
                clean(mon, root)
                cmd(b"reboot", b"AUNIVRA i686")
                cmd(b"cat data/new", b"\r\n"+text+b"\r\n")
                print(f"PASS {i+1}/{cycles} cycles, max observed stack {high} B", flush=True)


def endurance(root, boot, hours):
    """Advance the emulated PIT through many hours without resetting the VM."""
    data = root / "uptime.img"
    create(data)
    start = time.monotonic()
    with machine(disk=boot, data=data, fast_clock=True) as (cmd, serial, mon, _):
        serial.settimeout(120)
        elapsed = 0
        high = 0
        while elapsed < hours * 3600:
            # This program requests a real 60,000-tick sleep in user mode.
            # QEMU skips the host delay at HLT, but still delivers every IRQ.
            assert cmd(b"run sleep.elf", b"> ") == b"run sleep.elf\r\n> "
            stamp = cmd(b"uptime", b"seconds")
            now = int(re.search(rb"Uptime: (\d+) seconds", stamp)[1])
            assert now - elapsed >= 600, (elapsed, now)
            if elapsed:
                cmd(b"cat data/elapsed", f"\r\n{elapsed}\r\n".encode())
            cmd(f"save data/elapsed {now}".encode(), b"saved")
            cmd(b"run verify.elf", b"PASS memory")
            cmd(b"run fault.elf", b"fault vector 6")
            high = max(high, stack(cmd))
            clean(mon, root)
            if elapsed // 3600 != now // 3600 or not elapsed:
                print(f"PASS {now} guest seconds, {time.monotonic()-start:.1f} host seconds, stack {high} B", flush=True)
            elapsed = now
    with machine(disk=boot, data=data) as (cmd, *_):
        cmd(b"cat data/elapsed", f"\r\n{elapsed}\r\n".encode())
    print("PASS accelerated uptime and cold restart", elapsed, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--whpx", action="store_true")
    parser.add_argument("--cycles", type=int, default=0)
    parser.add_argument("--hours", type=int, default=0, help="extra accelerated TCG uptime test")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=BUILD) as folder:
        root = Path(folder)
        boot, data = root/"test.img", root/"data.img"
        fixtures(boot)
        create(data)
        original = boot.read_bytes()
        scaling(root, args.whpx)
        multitask(root, boot, args.whpx)
        applications(root, boot, data, args.whpx)
        persistence(root, boot, data, args.whpx)
        file_limits(root, boot, args.whpx)
        if not args.whpx:
            disk_errors(root, boot)
        platforms(root, args.whpx)
        if args.cycles:
            soak(root, boot, data, args.whpx, args.cycles)
        if args.hours:
            endurance(root, boot, args.hours)
        assert boot.read_bytes() == original
    print("PASS application tests", "WHPX" if args.whpx else "TCG")


if __name__ == "__main__":
    main()
