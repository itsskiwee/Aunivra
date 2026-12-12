"""Boot the actual release ROMs and disk on QEMU, with no external network."""
from contextlib import contextmanager, ExitStack
import json
from pathlib import Path
import re
import shutil
import socket
import struct
import subprocess
import tempfile
import time

BUILD = Path(__file__).resolve().parents[1] / "build"
QEMU = shutil.which("qemu-system-i386") or "C:/msys64/ucrt64/bin/qemu-system-i386.exe"
DISK = BUILD / "aunivra-expanded.img"
ROM = BUILD / "aunivra-expanded.rom"
MAC = bytes.fromhex("525400123456")
PEER = bytes.fromhex("020304050607")
LOCAL = bytes([10, 0, 2, 15])
REMOTE = bytes([10, 0, 2, 2])


def receive(sock, end=b"> "):
    buf = b""
    while not buf.endswith(end):
        part = sock.recv(8192)
        assert part, buf
        buf += part
    return buf


@contextmanager
def machine(rom=ROM, disk=None, ram=128, network=False, audio=None, *, data=None,
            whpx=False, cpu="pentium2,-apic", board="pc", fast_clock=False,
            fault=None, slow_data=False, banner=b"AUNIVRA i686"):
    with ExitStack() as stack:
        def listener():
            sock = stack.enter_context(socket.socket())
            sock.bind(("127.0.0.1", 0))
            sock.listen()
            sock.settimeout(8)
            return sock, "127.0.0.1:%d" % sock.getsockname()[1]

        com, address = listener()
        executable = QEMU
        if whpx:
            executable = str(Path(QEMU).with_name("qemu-system-x86_64.exe"))
            cpu = "qemu64,-apic,-svm"
        args = [executable, "-machine", board + (",pcspk-audiodev=tone" if audio else ""),
                "-cpu", cpu, "-m", f"{ram}K", "-nodefaults",
                "-display", "none", "-serial", "tcp:" + address, "-qmp", "stdio"]
        if whpx:
            args += ["-accel", "whpx,kernel-irqchip=off"]
        if fast_clock:
            args += ["-icount", "shift=3,align=off,sleep=off"]
        if rom:
            args += ["-bios", str(rom)]
        else:
            args += ["-vga", "std"]
        if disk:
            args += ["-drive", f"format=raw,if=ide,file={disk},snapshot=on"]
        if fault:
            # blkdebug sits below the raw format driver. Fail one operation
            # on the scratch slave and report the device error to the guest.
            spec = {"driver": "blkdebug", "node-name": "failed",
                    "image": {"driver": "file", "filename": str(data)},
                    "inject-error": [{"once": True, "immediately": True, "errno": 5, **fault}]}
            args += ["-blockdev", json.dumps(spec), "-blockdev", "driver=raw,node-name=data,file=failed",
                     "-device", "ide-hd,drive=data,bus=ide.0,unit=1,werror=report,rerror=report"]
        elif data:
            limit = ",throttling.iops-write=2" if slow_data else ""
            args += ["-drive", f"format=raw,if=ide,index=1,file={data}{limit}"]
        if audio:
            args += ["-audiodev", f"wav,id=tone,path={audio}"]
        if network:
            lan, address = listener()
            args += ["-netdev", "socket,id=lan,connect=" + address, "-device",
                     "ne2k_isa,netdev=lan,iobase=0x300,irq=9,mac=52:54:00:12:34:56"]
        p = stack.enter_context(subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE))
        stack.callback(p.kill)

        def qmp(name, **kw):
            p.stdin.write(json.dumps(dict(execute=name, arguments=kw)).encode() + b"\n")
            p.stdin.flush()
            while True:
                reply = json.loads(p.stdout.readline())
                if "event" not in reply:
                    assert "return" in reply, reply
                    return reply["return"]

        def monitor(command):
            return qmp("human-monitor-command", **{"command-line": command})

        serial = stack.enter_context(com.accept()[0])
        serial.settimeout(5)
        peer = stack.enter_context(lan.accept()[0]) if network else None
        if peer:
            peer.settimeout(2)
        assert "QMP" in json.loads(p.stdout.readline())
        qmp("qmp_capabilities")
        sizes = qmp("query-memory-size-summary")
        assert sizes["base-memory"] == ram * 1024 and not sizes["plugged-memory"], sizes
        greeting = receive(serial)
        assert b"AUNIVRA i686" in greeting and banner in greeting, greeting

        def command(line, expected):
            serial.sendall(line + b"\r")
            output = receive(serial)
            assert expected in output, output
            return output

        yield command, serial, monitor, peer
        qmp("quit")
        assert p.wait(timeout=5) == 0


def checksum(data):
    data += b"\0" * (len(data) % 2)
    total = sum(value for value, in struct.iter_unpack("!H", data))
    while total > 65535:
        total = (total >> 16) + (total & 65535)
    return struct.pack("!H", 65535 - total)


def packet(udp, response=False, payload=b"tiny test"):
    src, dst = (LOCAL, REMOTE) if response else (REMOTE, LOCAL)
    protocol = 17 if udp else 1
    if udp:
        ports = (7, 4321) if response else (4321, 7)
        length = struct.pack("!H", 8 + len(payload))
        body = struct.pack("!HH", *ports) + length + b"\0\0" + payload
        check = checksum(src + dst + b"\0\x11" + length + body)
        body = body[:6] + check + payload
    else:
        body = bytes([0 if response else 8, 0, 0, 0]) + b"abcd" + payload
        body = body[:2] + checksum(body) + body[4:]
    ip = struct.pack("!BBHHHBBH", 0x45, 0, 20 + len(body), 123, 0, 64, protocol, 0) + src + dst
    return (PEER + MAC if response else MAC + PEER) + b"\x08\0" + ip[:10] + checksum(ip) + ip[12:] + body


def network_test(peer):
    stream = peer.makefile("rb")

    def send(data, expected=None):
        data = data.ljust(60, b"\0")
        peer.sendall(struct.pack("!I", len(data)) + data)
        if expected:
            length, = struct.unpack("!I", stream.read(4))
            actual = stream.read(length)
            assert actual == expected.ljust(60, b"\0"), actual[:80]

    arp = bytes.fromhex("0806000108000604")
    send(b"\xff"*6 + PEER + arp + b"\0\1" + PEER + REMOTE + bytes(6) + LOCAL,
         PEER + MAC + arp + b"\0\2" + MAC + LOCAL + PEER + REMOTE)
    for index in (16, 24, 36, 44):
        bad = bytearray(packet(True))
        bad[index] ^= 1
        send(bad)
    send(packet(False, payload=b"x"*256)[:60])
    # Repeated maximum-size and odd-length frames cross the end of NIC RAM.
    for i in range(24):
        data = bytes([i]) * (1472 - i)
        send(packet(i % 2, payload=data), packet(i % 2, True, data))
    stream.close()


def check_ram(mon, temp, ram, expanded):
    # Inspect the guest's actual physical memory outside the claimed ranges.
    path = (temp / "ram.bin").as_posix()
    assert not mon(f'pmemsave 0 {ram * 1024} "{path}"')
    memory = Path(path).read_bytes()
    assert len(memory) == ram * 1024
    assert not any(memory[:0x1000]) and not any(memory[0x7000:0x7400])
    assert not any(memory[0x7e00:0x9000])  # includes the cleared user page
    if expanded:
        assert not any(memory[0x9000:]), "program or page tables left behind"
    else:
        assert not any(memory[0x7e00:])


def check(temp):
    for ram in (128, 32):
        with machine(BUILD / "aunivra-tiny.rom", ram=ram) as (cmd, serial, mon, _):
            assert b"disk" not in cmd(b"help", b"version")
            cmd(b"vex\x08rsion", b"Aunivra i686")
            cmd(b"x"*49, b"line too long")
            cmd(b"clear", b"\x1b[2J")
            for key in ("h", "e", "l", "p", "ret"):
                mon("sendkey " + key + " 10")
                time.sleep(.05)
            assert b"version" in receive(serial)
            assert "HLT=1" in mon("info registers")
            check_ram(mon, temp, ram, False)
            cmd(b"reboot", b"AUNIVRA i686")
            print(ram, "KiB core and reset", cmd(b"mem", b"stack"))
    wav = temp / "beep.wav"
    with machine(disk=DISK, network=True, audio=wav) as (cmd, _, mon, peer):
        cmd(b"disk", b"128 LBA28")
        cmd(b"readsector 0", b"FAFC")
        cmd(b"readsector 128", b"out of range")
        cmd(b"readsector 268435456", b"out of range")
        cmd(b"readsector 4294967296", b"usage")
        cmd(b"ls", b"license.txt")
        cmd(b"cat readme.txt", b"read-only boot volume")
        cmd(b"cat license.txt", b"SOFTWARE")
        cmd(b"cat ../readme.txt", b"file not found")
        cmd(b"beep", b"beep\r\nbeep")
        cmd(b"net", b"52:54:00:12:34:56")
        network_test(peer)
        cmd(b"netpoll", b"received 30 sent 25")
        for _ in range(2):
            cmd(b"run hello.bin", b"Hello from ring 3")
            cmd(b"run hello.elf Blue Moon", b"Hello Blue Moon!")
            cmd(b"run verify.elf", b"PASS memory, files and timer")
        time.sleep(1.05)
        assert b"Uptime: 0 " not in cmd(b"uptime", b"seconds")
        result = cmd(b"mem", b"high water")
        assert 0 < int(re.search(rb"water: (\d+)", result)[1]) < 2048
        check_ram(mon, temp, 128, True)
        print("128 KiB expanded", result)
    assert any(wav.read_bytes()[44:]), "no speaker samples"
    with machine() as (cmd, serial, mon, _):
        cmd(b"disk", b"failed")
        cmd(b"net", b"unavailable")
        cmd(b"version", b"Aunivra")
        mon("nmi")
        assert b"FATAL CPU EXCEPTION 2 error 0" in receive(serial, b"\n")
        assert "HLT=1" in mon("info registers")
    with machine(None, DISK, 1024) as (cmd, *_):
        cmd(b"ls", b"readme.txt")
        cmd(b"run hello.bin", b"Hello from ring 3")
    bad_disk = temp / "fixture.img"
    image = bytearray(DISK.read_bytes())
    start = image.index(b"Hello from ring 3") - 12
    for code, expected in [
        (b"\x0f\x0b", b"fault"),                     # undefined instruction
        (b"\xa1\x00\x10\x00\x00", b"fault"),         # supervisor page
        (bytes.fromhex("b8ff8f0000ba02000000cd30"), b"invalid program output"),
    ]:
        image[start:start+len(code)] = code
        bad_disk.write_bytes(image)
        with machine(disk=bad_disk) as (cmd, *_):
            cmd(b"run hello.bin", expected)
            cmd(b"version", b"Aunivra")
    image[49*512] ^= 1
    bad_disk.write_bytes(image)
    with machine(disk=bad_disk) as (cmd, *_):
        cmd(b"ls", b"invalid volume")
        cmd(b"mem", b"high water")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir=BUILD) as folder:
        check(Path(folder))
    print("PASS text kernel")
