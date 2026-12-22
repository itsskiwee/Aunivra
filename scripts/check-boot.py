"""Boot built regression images and verify serial, idle, and framebuffer output."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import socket
import struct
import subprocess
import time

ROOT = Path(__file__).resolve().parents[1]
BUILD = ROOT / "build"
QEMU_DIR = Path("C:/msys64/ucrt64")
FONT = (ROOT / "crates/kernel/src/font8x16.bin").read_bytes()
def prompt_row(mode):
    # The 64-bit boot program writes USER_HELLO before the shell prompt.
    return 4 if mode == "pentium2" else 5


class Machine:
    def __init__(self, mode, image, log, qemu, ovmf, *, debugger=False, serial=True,
                 no_8042=False, no_acpi=False, memory_mb=None, snapshot=True, nvme=False, virtio=False, cores=1,
                 network=False, extra_devices=()):
        self.log = BUILD / f"{log}.log"
        self.log.unlink(missing_ok=True)
        address = self.free_address()
        if debugger:
            self.gdb_address = self.free_address()
            gdb_host, gdb_port = self.gdb_address
            debug_args = ["-gdb", f"tcp:{gdb_host}:{gdb_port}", "-qtest", "stdio"]
        else:
            debug_args = []
        firmware = (
            ["-machine", "q35", "-m", str(memory_mb or 128), "-drive",
             f"if=pflash,format=raw,readonly=on,file={ovmf}"]
            if mode == "uefi"
            else ["-machine", "pc" + (",i8042=off" if no_8042 else ""),
                  "-cpu", mode, "-m", str(memory_mb or 32), "-boot", "c"]
        )
        if no_acpi:
            firmware[1] += ",acpi=off"
        if cores < 1:
            raise ValueError("cores must be positive")
        if nvme and virtio:
            raise ValueError("select only one disk interface")
        disk = (
            ["-drive", f"if=none,id=aunivra_nvme,format=raw,file={image},snapshot={'on' if snapshot else 'off'}",
             "-device", "nvme,drive=aunivra_nvme,serial=AUNIVRA_TEST"]
            if nvme else
            ["-drive", f"if=none,id=aunivra_virtio,format=raw,file={image},snapshot={'on' if snapshot else 'off'}",
             "-device", "virtio-blk-pci,drive=aunivra_virtio,disable-modern=on,bootindex=1"]
            if virtio else ["-drive", f"format=raw,file={image},snapshot={'on' if snapshot else 'off'}"]
        )
        net = ["-netdev", "user,id=aunivra_net", "-device",
               "virtio-net-pci,netdev=aunivra_net,disable-modern=on"] if network else []
        self.process = subprocess.Popen(
            [qemu, "-accel", "tcg,tb-size=64", "-smp", str(cores), *firmware,
             *disk, *net, *extra_devices,
             "-display", "none", "-no-reboot", "-serial", f"file:{self.log}" if serial else "none",
             "-qmp", f"tcp:{address[0]}:{address[1]},server=on,wait=off", *debug_args],
            cwd=BUILD,
            stdin=subprocess.PIPE if debugger else None,
            stdout=subprocess.PIPE if debugger else None,
        )
        try:
            self.socket = self.wait(lambda: self.connect(address))
            self.stream = self.socket.makefile("rwb")
            self.stream.readline()
            self.qmp("qmp_capabilities")
        except BaseException:
            self.process.kill()
            self.process.wait()
            raise

    @staticmethod
    def free_address():
        with socket.socket() as port:
            port.bind(("127.0.0.1", 0))
            return port.getsockname()

    @staticmethod
    def connect(address):
        try:
            connection = socket.create_connection(address, 0.5)
            connection.settimeout(5)
            return connection
        except (ConnectionRefusedError, TimeoutError):
            return None

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.stream.close()
        self.socket.close()
        if self.process.poll() is None:
            self.process.terminate()
        self.process.wait(timeout=5)
        if self.process.stdin:
            self.process.stdin.close()
            self.process.stdout.close()

    def serial(self):
        return self.log.read_text(errors="replace") if self.log.exists() else ""

    def wait(self, predicate):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline and self.process.poll() is None:
            result = predicate()
            if result:
                return result
            time.sleep(0.025)
        raise AssertionError(f"{self.log.name}: timed out or reset\n{self.serial()}")

    def qmp(self, command, **args):
        self.stream.write(json.dumps({"execute": command, "arguments": args}).encode() + b"\n")
        self.stream.flush()
        while True:
            reply = json.loads(self.stream.readline())
            if "return" in reply:
                return reply["return"]
            if "error" in reply:
                raise AssertionError(reply["error"])

    def hmp(self, command):
        return self.qmp("human-monitor-command", **{"command-line": command})

    def idle(self):
        def halted_registers():
            registers = self.hmp("info registers")
            return registers if "HLT=1" in registers else None
        return self.wait(halted_registers)

    def key(self, key):
        self.hmp(f"sendkey {key} 5")
        time.sleep(0.04)

    def qtest(self, command):
        self.process.stdin.write(command.encode() + b"\n")
        self.process.stdin.flush()
        status, *values = self.process.stdout.readline().split()
        assert status == b"OK", (command, status, values)
        return values

    def inject_byte(self, byte, aux=False):
        self.qtest("outb 0x64 0xd3" if aux else "outb 0x64 0xd2")
        self.qtest(f"outb 0x60 {byte:#x}")

    def send_bytes(self, *values, aux=False):
        for byte in values:
            # Serialize at the single-byte controller output register.
            self.wait(lambda: not (int(self.qtest("inb 0x64")[0], 16) & 1))
            self.inject_byte(byte, aux)
        self.wait(lambda: not (int(self.qtest("inb 0x64")[0], 16) & 1))

    def screenshot(self, name):
        path = BUILD / f"{name}.ppm"
        self.qmp("screendump", filename=path.name)
        with path.open("rb") as image:
            assert image.readline() == b"P6\n"
            width, height = map(int, image.readline().split())
            assert image.readline() == b"255\n"
            pixels = image.read()
        assert len(pixels) == width * height * 3
        return width, height, pixels


def glyph(screen, column, row, char):
    width, _, pixels = screen
    for dy, bits in enumerate(FONT[ord(char) * 16:ord(char) * 16 + 16]):
        for dx in range(8):
            offset = ((row * 16 + dy) * width + column * 8 + dx) * 3
            color = 0xaa if bits & (0x80 >> dx) else 0
            assert pixels[offset:offset + 3] == bytes([color]) * 3, (column, row, char)


def wait_glyph(vm, name, column, row, char):
    return vm.wait(lambda: _has_glyph(vm.screenshot(name), column, row, char))


def _has_glyph(screen, column, row, char):
    try:
        glyph(screen, column, row, char)
        return True
    except AssertionError:
        return False


def check_console(vm, mode):
    text = vm.wait(lambda: "AUNIVRA: KEYBOARD_READY" in vm.serial() and vm.serial())
    for marker in ("KERNEL_ENTRY", "BOOT_INFO_OK", "FRAMEBUFFER_READY", "IDENTITY_MAP_REMOVED"):
        assert f"AUNIVRA: {marker}" in text
    vm.idle()
    row = prompt_row(mode)
    screen = vm.screenshot(f"idle-{mode}")
    glyph(screen, 0, row, "/")
    glyph(screen, 1, row, ">")
    glyph(screen, 2, row, " ")
    for key in ("a", "b", "backspace"):
        vm.key(key)
        vm.idle()
    screen = vm.screenshot(f"echo-{mode}")
    glyph(screen, 3, row, "a")
    glyph(screen, 4, row, " ")

    columns = screen[0] // 8
    for _ in range(columns - 4):
        vm.key("a")
    vm.key("b")
    vm.idle()
    screen = vm.screenshot(f"wrap-{mode}")
    glyph(screen, columns - 1, row, "a")
    glyph(screen, 0, row + 1, "b")
    vm.key("backspace")
    vm.key("backspace")
    vm.idle()
    screen = vm.screenshot(f"erase-{mode}")
    glyph(screen, 0, row + 1, " ")
    glyph(screen, columns - 1, row, " ")

    rows = screen[1] // 16
    for _ in range(rows + 3):
        vm.key("ret")
    vm.idle()
    screen = vm.screenshot(f"scroll-{mode}")
    for row in range(rows):
        glyph(screen, 0, row, "/")
        glyph(screen, 1, row, ">")
        glyph(screen, 2, row, " ")
        glyph(screen, columns - 1, row, " ")
    assert "AUNIVRA: KEYBOARD_DATA_ERROR" not in vm.serial()
    assert "AUNIVRA: EXCEPTION" not in vm.serial()


def check_idle_edge(vm, mode):
    row = prompt_row(mode)
    vm.wait(lambda: "AUNIVRA: KEYBOARD_READY" in vm.serial())
    vm.idle()
    # Put PIT channel 0 in one-shot mode with a count of one. After its
    # terminal count there are no periodic wakeups on either PIC or IOAPIC.
    vm.qtest("outb 0x43 0x30")
    vm.qtest("outb 0x40 1")
    vm.qtest("outb 0x40 0")

    def pit_expired():
        vm.qtest("outb 0x43 0xe2")  # latch channel 0 status
        return int(vm.qtest("inb 0x40")[0], 16) & 0x80

    vm.wait(pit_expired)
    vm.send_bytes(0x1e)
    wait_glyph(vm, f"idle-edge-{mode}", 3, row, "a")
    registers = vm.idle()
    # HLT saves the next IP. The preceding two bytes must be STI; HLT.
    address = int(re.search(r"(?:RIP|EIP)=([0-9a-f]+)", registers)[1], 16) - 2
    with socket.create_connection(vm.gdb_address, 5) as connection, connection.makefile("rb") as rsp:
        def reply():
            assert rsp.read(1) == b"$"
            data = bytearray()
            while (byte := rsp.read(1)) != b"#":
                assert byte
                data += byte
            assert int(rsp.read(2), 16) == sum(data) % 256
            connection.sendall(b"+")
            return data

        def packet(command, receive=True):
            data = command.encode()
            connection.sendall(b"$" + data + b"#" + f"{sum(data) % 256:02x}".encode())
            assert rsp.read(1) == b"+"
            return reply() if receive else None

        packet("?")
        assert packet(f"m{address:x},2") == b"fbf4"
        assert packet(f"Z1,{address:x},1") == b"OK"
        packet("c", receive=False)
        # The matching key release wakes the guest and returns it to the
        # empty-queue breakpoint after the already-visible 'a'.
        vm.inject_byte(0x9e)
        assert reply().startswith((b"T05", b"S05"))
        stopped = vm.hmp("info registers")
        assert int(re.search(r"(?:RIP|EIP)=([0-9a-f]+)", stopped)[1], 16) == address
        assert not int(re.search(r"(?:RFL|EFL)=([0-9a-f]+)", stopped)[1], 16) & 0x200
        # Inject Set 1 make code B into the 8042 output buffer with IF clear.
        vm.inject_byte(0x30)
        assert packet(f"z1,{address:x},1") == b"OK"
        packet("c", receive=False)
        wait_glyph(vm, f"idle-edge-{mode}", 4, row, "b")
        # Restore the kernel's PIT mode 3 and 100 Hz divisor (11931).
        vm.qtest("outb 0x43 0x36")
        vm.qtest("outb 0x40 0x9b")
        vm.qtest("outb 0x40 0x2e")

    # Translated Set 1 Print Screen make/break contains extended fake Shift
    # bytes. Check ordinary make/break and real Shift across both sequences.
    vm.send_bytes(0xe0, 0x2a, 0xe0, 0x37, 0x2e, 0xae,
                  0x2a, 0xe0, 0xb7, 0xe0, 0xaa, 0x20, 0xa0, 0xaa, 0x12, 0x92)
    # Caps typematic, Shift XOR Caps, full Pause, and a truncated Pause
    # followed immediately by a printable make code.
    vm.send_bytes(0x3a, 0x3a, 0xba, 0x21, 0xa1, 0x36, 0x22, 0xa2, 0xb6,
                  0x3a, 0xba, 0xe1, 0x1d, 0x45, 0xe1, 0x9d, 0xc5,
                  0xe1, 0x1d, 0x23, 0xa3)
    wait_glyph(vm, f"scancodes-{mode}", 10, row, "h")
    screen = vm.screenshot(f"scancodes-{mode}")
    for column, char in enumerate("abcDeFgh ", start=3):
        glyph(screen, column, row, char)

    # A keyboard overrun in a partial extended sequence must report an error
    # and allow the next Enter through. Check the production IRQ1 path.
    vm.send_bytes(0xe0, 0x00, 0x1c, 0x9c)
    # Enter prints the unknown-command diagnostic before the next prompt.
    wait_glyph(vm, f"malformed-{mode}", 0, row + 2, "/")
    assert vm.serial().count("AUNIVRA: KEYBOARD_DATA_ERROR") == 1
    assert "AUNIVRA: EXCEPTION" not in vm.serial()

    # An unsynchronized AUX byte, a partial packet interrupted by a key, and
    # ninth-bit movement on both axes. Y is positive up in the kernel API.
    vm.send_bytes(0x04, 0x1e, aux=True)
    vm.send_bytes(0x2c, 0xac)
    vm.send_bytes(0x40, 0xc8, aux=True)
    wait_glyph(vm, f"interleaved-{mode}", 3, row + 2, "z")
    vm.wait(lambda: "AUNIVRA: POINTER dx=-192 dy=200 buttons=6" in vm.serial())
    # X counter overflow suppresses X motion but preserves Y and buttons.
    vm.send_bytes(0x69, 0xff, 0xfe, aux=True)
    vm.wait(lambda: "AUNIVRA: POINTER dx=0 dy=-2 buttons=1" in vm.serial())


def check_pointer(vm):
    vm.wait(lambda: "AUNIVRA: MOUSE_READY" in vm.serial())
    # Go through the emulated mouse itself, including its IRQ12 and PIC cascade.
    vm.qmp("input-send-event", events=[
        {"type": "rel", "data": {"axis": "x", "value": -7}},
        {"type": "rel", "data": {"axis": "y", "value": 4}},
        {"type": "btn", "data": {"button": "left", "down": True}},
    ])
    vm.wait(lambda: "AUNIVRA: POINTER dx=-7 dy=-4 buttons=1" in vm.serial())
    vm.qmp("input-send-event", events=[
        {"type": "btn", "data": {"button": "left", "down": False}},
    ])
    vm.wait(lambda: "AUNIVRA: POINTER dx=0 dy=0 buttons=0" in vm.serial())


def check_input_fixture(vm, mode):
    row = prompt_row(mode)
    vm.wait(lambda: "AUNIVRA: SPURIOUS_IRQ_RETURNED" in vm.serial())
    vm.wait(lambda: "AUNIVRA: MOUSE_QUEUE_OVERFLOW" in vm.serial())
    wait_glyph(vm, f"overflow-{mode}", 17, row, "o")
    check_pointer(vm)
    vm.key("p")
    wait_glyph(vm, f"overflow-{mode}", 18, row, "p")
    screen = vm.screenshot(f"overflow-{mode}")
    for col, char in enumerate("abcdefghijklmnop ", start=3):
        glyph(screen, col, row, char)
    log = vm.serial()
    for marker in ("KEYBOARD_DATA_ERROR", "KEYBOARD_QUEUE_OVERFLOW", "MOUSE_QUEUE_OVERFLOW"):
        assert log.count("AUNIVRA: " + marker) == 1
    assert "AUNIVRA: POINTER dx=1 dy=1 buttons=0" not in log
    assert "AUNIVRA: EXCEPTION" not in log


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--qemu", default=shutil.which("qemu-system-x86_64") or
                        QEMU_DIR / "bin/qemu-system-x86_64.exe")
    parser.add_argument("--ovmf", default=os.environ.get("AUNIVRA_OVMF_CODE") or
                        QEMU_DIR / "share/qemu/edk2-x86_64-code.fd")
    args = parser.parse_args()
    for mode in ("max", "pentium2", "uefi"):
        with Machine(mode, "aunivra-hybrid.img", f"release-{mode}", args.qemu, args.ovmf) as vm:
            check_console(vm, mode)
            assert "AUNIVRA: INTERRUPT_CONTROLLER=APIC" in vm.serial()
            vm.wait(lambda: vm.serial().count("AUNIVRA: TIMER_ALIVE") >= 2)
        with Machine(mode, "aunivra-hybrid-exception.img", f"exception-{mode}",
                     args.qemu, args.ovmf) as vm:
            marker = "AUNIVRA: EXCEPTION vector=0x0000000000000006"
            vm.wait(lambda: marker in vm.serial())
            assert vm.serial().index("IDENTITY_MAP_REMOVED") < vm.serial().index(marker)
            assert "error=0x0000000000000000" in vm.serial()
            assert " ip=0x" not in vm.serial()[vm.serial().index(marker):].splitlines()[0]
            assert "KEYBOARD_READY" not in vm.serial()
            vm.idle()
        with Machine(mode, "aunivra-hybrid-exception-error.img", f"exception-error-{mode}",
                     args.qemu, args.ovmf) as vm:
            marker = "AUNIVRA: EXCEPTION vector=0x000000000000000d error=0x0000000000000038"
            text = vm.wait(lambda: marker in vm.serial() and vm.serial())
            assert text.index("IDENTITY_MAP_REMOVED") < text.index(marker)
            vm.idle()
        with Machine(mode, "aunivra-hybrid-double-fault.img", f"double-fault-{mode}",
                     args.qemu, args.ovmf) as vm:
            marker = "AUNIVRA: EXCEPTION vector=0x0000000000000008 error=0x0000000000000000"
            text = vm.wait(lambda: marker in vm.serial() and vm.serial())
            assert text.index("IDENTITY_MAP_REMOVED") < text.index(marker)
            assert "KEYBOARD_READY" not in text
            vm.idle()
        with Machine(mode, "aunivra-hybrid-unexpected-irq.img", f"unexpected-irq-{mode}",
                     args.qemu, args.ovmf) as vm:
            marker = "AUNIVRA: UNEXPECTED_IRQ vector=0x0000000000000023 error=0x0000000000000000"
            text = vm.wait(lambda: marker in vm.serial() and vm.serial())
            assert text.index("INTERRUPT_CONTROLLER=") < text.index(marker)
            vm.idle()
        with Machine(mode, "aunivra-hybrid.img", f"idle-edge-{mode}",
                     args.qemu, args.ovmf, debugger=True) as vm:
            check_idle_edge(vm, mode)
            check_pointer(vm)
        with Machine(mode, "aunivra-hybrid-input.img", f"input-fixture-{mode}",
                     args.qemu, args.ovmf) as vm:
            check_input_fixture(vm, mode)
        print(f"PASS {mode}", flush=True)
    for mode in ("max", "pentium2"):
        with Machine(mode, "aunivra-hybrid-input.img", f"pic-{mode}", args.qemu, args.ovmf,
                     no_acpi=True) as vm:
            vm.wait(lambda: "AUNIVRA: INTERRUPT_CONTROLLER=PIC" in vm.serial())
            vm.wait(lambda: vm.serial().count("AUNIVRA: TIMER_ALIVE") >= 2)
            check_input_fixture(vm, mode)
            print(f"PASS {mode} PIC fallback without ACPI", flush=True)
    with Machine("max", "aunivra-hybrid.img", "no-8042", args.qemu, args.ovmf,
                 no_8042=True) as vm:
        text = vm.wait(lambda: "AUNIVRA: IDLE" in vm.serial() and vm.serial())
        assert "AUNIVRA: KEYBOARD_UNAVAILABLE" in text
        assert "AUNIVRA: MOUSE_UNAVAILABLE" in text
        # The first tick may occur during the boot program, before the shell
        # starts reporting ticks. Two elapsed seconds prove the timer is live.
        vm.wait(lambda: vm.serial().count("AUNIVRA: TIMER_ALIVE") >= 2)
        vm.idle()
        print("PASS BIOS without 8042", flush=True)
    with Machine("max", "aunivra-hybrid.img", "no-com1", args.qemu, args.ovmf,
                 serial=False) as vm:
        def prompt_visible():
            try:
                glyph(vm.screenshot("no-com1"), 0, prompt_row("max"), "/")
            except (AssertionError, ValueError):
                return False
            return True
        vm.wait(prompt_visible)
        vm.idle()
        print("PASS BIOS without COM1", flush=True)
    for case, marker in (("exact", "KEYBOARD_READY"), ("overflow", "BIOS_ERROR=0xB004")):
        with Machine("max", f"aunivra-bios-e820-{case}.img", f"e820-{case}",
                     args.qemu, args.ovmf) as vm:
            vm.wait(lambda: marker in vm.serial())
            if case == "overflow":
                assert "KERNEL_ENTRY" not in vm.serial()
            print(f"PASS E820 {case}", flush=True)

    bios = (BUILD / "aunivra-bios.img").read_bytes()
    broken = bytearray(bios)
    # Locate the x86-64 BIOS disk address packet in stage 2.
    dap_offset = bios.index(bytes.fromhex("00000010") + struct.pack("<Q", 17), 512, 17 * 512)
    struct.pack_into("<Q", broken, dap_offset + 4, len(bios) // 512)
    for case, image, marker in (
        ("stage2", bios[:512], "BIOS_ERROR=0xB001"),
        ("kernel", broken, "BIOS_ERROR=0xB003"),
    ):
        path = BUILD / f"bios-invalid-{case}.img"
        path.write_bytes(image)
        with Machine("max", path.name, path.stem, args.qemu, args.ovmf) as vm:
            vm.wait(lambda: marker in vm.serial())
            assert "KERNEL_ENTRY" not in vm.serial()
            print(f"PASS BIOS bad {case} read", flush=True)


if __name__ == "__main__":
    main()
