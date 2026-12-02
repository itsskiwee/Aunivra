"""Exercise the interactive shell in the already-built BIOS and UEFI image."""

import os
import runpy
from pathlib import Path
import struct
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
BUILD = ROOT / "build"
QEMU_DIR = Path("C:/msys64/ucrt64")
BOOT = runpy.run_path(str(ROOT / "scripts/check-boot.py"), run_name="aunivra_check_boot")
Machine = BOOT["Machine"]


def text_rows(screen):
    width, height, pixels = screen
    font = (ROOT / "crates/kernel/src/font8x16.bin").read_bytes()
    decode = {font[i:i + 16]: chr(code) if 32 <= code < 127 else " "
              for code in range(256) for i in (code * 16,)}
    rows = []
    for cell_y in range(height // 16):
        line = []
        for cell_x in range(width // 8):
            glyph = bytearray()
            for dy in range(16):
                bits = 0
                for dx in range(8):
                    offset = ((cell_y * 16 + dy) * width + cell_x * 8 + dx) * 3
                    if pixels[offset] > 64:
                        bits |= 0x80 >> dx
                glyph.append(bits)
            line.append(decode.get(bytes(glyph), "?"))
        rows.append("".join(line).rstrip())
    return rows


def wait_text(vm, name, expected):
    return vm.wait(lambda: any(expected in row for row in text_rows(vm.screenshot(name))))


def user_output(vm):
    return vm.serial().replace("AUNIVRA: USER_OUTPUT ", "")


def send_mouse(vm, dx=0, dy=0, down=None):
    events = []
    if dx:
        events.append({"type": "rel", "data": {"axis": "x", "value": dx}})
    if dy:
        events.append({"type": "rel", "data": {"axis": "y", "value": dy}})
    if down is not None:
        events.append({"type": "btn", "data": {"button": "left", "down": down}})
    vm.qmp("input-send-event", events=events)


def mouse_step(vm, dx=0, dy=0, down=None):
    before = vm.serial().count("AUNIVRA: POINTER")
    send_mouse(vm, dx, dy, down)
    vm.wait(lambda: vm.serial().count("AUNIVRA: POINTER") > before)


def move_pointer(vm, dx, dy):
    while dx or dy:
        step_x = max(-100, min(100, dx))
        step_y = max(-100, min(100, dy))
        mouse_step(vm, step_x, step_y)
        dx -= step_x
        dy -= step_y


def window_column(vm, name):
    for row in text_rows(vm.screenshot(name)):
        if "AUNIVRA /" in row:
            return row.index("AUNIVRA /")
    return None


def type_command(vm, command):
    keymap = {" ": "spc", "/": "slash", "-": "minus", ".": "dot"}
    for character in command:
        vm.key(keymap.get(character, character))
        time.sleep(0.2)
    vm.key("ret")


def build_filesystem_fixture():
    large_file = BUILD / "BIGFILE.TXT"
    corrupt_file = BUILD / "BADCHAIN.BIN"
    shell_note = BUILD / "USERNOTE.TXT"
    child_fault = BUILD / "CHILDERR.ELF"
    child_wait = BUILD / "CHILDWT.ELF"
    image_path = BUILD / "aunivra-shell-test.img"
    large_file.write_bytes(b"x" * 4096)
    corrupt_file.write_bytes(b"c" * 1024)
    shell_note.write_bytes(b"Aunivra user shell filesystem test\n")
    subprocess.run([sys.executable, str(ROOT / "scripts/make-user-elf.py"),
                    "--output", str(child_fault), "--fault"], check=True, cwd=ROOT)
    subprocess.run([sys.executable, str(ROOT / "scripts/make-user-elf.py"),
                    "--output", str(child_wait), "--poll-event-kind", "key",
                    "--poll-event-code", "0x2e"], check=True, cwd=ROOT)
    command = [
        sys.executable, str(ROOT / "scripts/pack-hybrid.py"),
        "--loader", "target/x86_64-unknown-none/release/aunivra-loader-bios",
        "--kernel64", "target/x86_64-unknown-none/release/aunivra-kernel",
        "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
        "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
        "--kernel-elf", "target/x86_64-unknown-none/release/aunivra-kernel",
        "--extra-file", f"SHELL.ELF={ROOT / 'target/x86_64-unknown-none/release/aunivra-user-shell'}",
        "--user-elf", "build/INIT.ELF",
        "--extra-file", f"BIGFILE.TXT={large_file}",
        "--extra-file", f"BADCHAIN.BIN={corrupt_file}",
        "--extra-file", f"USERNOTE.TXT={shell_note}",
        "--extra-file", f"CHILDERR.ELF={child_fault}",
        "--extra-file", f"CHILDWT.ELF={child_wait}",
        "--output", str(image_path),
    ]
    subprocess.run(command, check=True, cwd=ROOT)

    image = bytearray(image_path.read_bytes())
    volume_lba = struct.unpack_from("<I", image, 446 + 8)[0]
    volume = volume_lba * 512
    sectors_per_cluster = image[volume + 13]
    reserved = struct.unpack_from("<H", image, volume + 14)[0]
    fat_sectors = struct.unpack_from("<H", image, volume + 22)[0]
    fat_count = image[volume + 16]
    root_entries = struct.unpack_from("<H", image, volume + 17)[0]
    root_sectors = (root_entries * 32 + 511) // 512
    data_sector = reserved + fat_count * fat_sectors + root_sectors
    root_offset = volume + (reserved + fat_count * fat_sectors) * 512
    aunivra = root_offset + next(
        index for index in range(0, root_entries * 32, 32)
        if image[root_offset + index:root_offset + index + 11] == b"AUNIVRA    "
    )
    directory_cluster = struct.unpack_from("<H", image, aunivra + 26)[0]
    directory_offset = volume + (data_sector + (directory_cluster - 2) * sectors_per_cluster) * 512
    bad_entry = directory_offset + next(
        index for index in range(0, sectors_per_cluster * 512, 32)
        if image[directory_offset + index:directory_offset + index + 11] == b"BADCHAINBIN"
    )
    first_cluster = struct.unpack_from("<H", image, bad_entry + 26)[0]
    fat_offset = volume + reserved * 512 + first_cluster * 2
    struct.pack_into("<H", image, fat_offset, 0xfff7)
    image_path.write_bytes(image)
    return image_path.name


def build_fat32_fixture():
    """Build a FAT32 hybrid image to exercise the bounded kernel reader."""
    image_path = BUILD / "aunivra-fat32-test.img"
    total_sectors = 70_000
    start_lba = 2048
    reserved = 32
    fat_count = 2
    sectors_per_cluster = 1
    fat_sectors = 1
    while True:
        clusters = total_sectors - reserved - fat_count * fat_sectors
        needed = ((clusters + 2) * 4 + 511) // 512
        if needed == fat_sectors:
            break
        fat_sectors = needed
    data_start = reserved + fat_count * fat_sectors
    volume = bytearray(total_sectors * 512)
    boot = memoryview(volume)[:512]
    boot[0:3] = b"\xeb\x58\x90"
    boot[3:11] = b"AUNIVRA "
    struct.pack_into("<HBHBHHBHHHII", boot, 11, 512, sectors_per_cluster,
                      reserved, fat_count, 0, 0, 0xF8, 0, 63, 255, start_lba, total_sectors)
    struct.pack_into("<IHHIHH", boot, 36, fat_sectors, 0, 0, 2, 1, 6)
    boot[64] = 0x80
    boot[66] = 0x29
    struct.pack_into("<I", boot, 67, 0x41554E49)
    boot[71:82] = b"AUNIVRA    "
    boot[82:90] = b"FAT32   "
    boot[510:512] = b"\x55\xaa"

    files = {
        "EFI/BOOT/BOOTX64.EFI": (ROOT / "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi").read_bytes(),
        "AUNIVRA/KERNEL64.ELF": (ROOT / "target/x86_64-unknown-none/release/aunivra-kernel").read_bytes(),
        "AUNIVRA/INIT.ELF": (BUILD / "INIT.ELF").read_bytes(),
        "AUNIVRA/SHELL.ELF": (ROOT / "target/x86_64-unknown-none/release/aunivra-user-shell").read_bytes(),
        "AUNIVRA/BIGFILE.TXT": b"x" * 4096,
        "AUNIVRA/BADCHAIN.BIN": b"c" * 1024,
        "AUNIVRA/USERNOTE.TXT": b"Aunivra user shell filesystem test\n",
        "AUNIVRA/CHILDERR.ELF": (BUILD / "CHILDERR.ELF").read_bytes(),
        "AUNIVRA/CHILDWT.ELF": (BUILD / "CHILDWT.ELF").read_bytes(),
    }
    children = {"": []}
    for path, data in files.items():
        parts = path.split("/")
        parent = ""
        for part in parts[:-1]:
            current = f"{parent}/{part}" if parent else part
            children.setdefault(current, [])
            parent = current
        children.setdefault(parent, []).append((parts[-1], data, False))
    for directory in list(children):
        if directory:
            parent = directory.rpartition("/")[0]
            children.setdefault(parent, []).append((directory.rpartition("/")[2], None, True))

    fat = [0x0FFFFFF8, 0x0FFFFFFF, 0x0FFFFFFF]
    next_cluster = 3
    cluster_data = {}
    directory_clusters = {"": 2}
    for directory in children:
        if directory:
            directory_clusters[directory] = next_cluster
            fat.append(0x0FFFFFFF)
            next_cluster += 1

    def reserve(data):
        nonlocal next_cluster
        count = max(1, (len(data) + 511) // 512) if data else 0
        chain = list(range(next_cluster, next_cluster + count))
        next_cluster += count
        for index, cluster in enumerate(chain):
            fat.append(chain[index + 1] if index + 1 < count else 0x0FFFFFFF)
            chunk = data[index * 512:(index + 1) * 512]
            cluster_data[cluster] = chunk.ljust(512, b"\0")
        return chain[0] if chain else 0

    bad_chain = None
    for directory, entries in children.items():
        rows = []
        if directory:
            own = directory_clusters[directory]
            parent = directory_clusters[directory.rpartition("/")[0]]
            rows.extend([(b".          ", 0x10, own, 0), (b"..         ", 0x10, parent, 0)])
        for name, data, is_dir in entries:
            short = name.partition(".")[0].upper().encode().ljust(8, b" ")[:8]
            ext = name.partition(".")[2].upper().encode().ljust(3, b" ")[:3]
            if is_dir:
                cluster = directory_clusters[f"{directory}/{name}" if directory else name]
                size = 0
                attributes = 0x10
            else:
                cluster = reserve(data)
                if directory == "AUNIVRA" and name == "BADCHAIN.BIN":
                    bad_chain = cluster
                size = len(data)
                attributes = 0x20
            rows.append((short + ext, attributes, cluster, size))
        raw = bytearray()
        for name, attributes, cluster, size in rows:
            entry = bytearray(32)
            entry[:11] = name
            entry[11] = attributes
            struct.pack_into("<H", entry, 20, (cluster >> 16) & 0xFFFF)
            struct.pack_into("<H", entry, 26, cluster & 0xFFFF)
            struct.pack_into("<I", entry, 28, size)
            raw.extend(entry)
        raw.extend(b"\0" * (512 - len(raw) % 512))
        cluster = directory_clusters[directory]
        cluster_data[cluster] = bytes(raw[:512])
    # Mark the first cluster of BADCHAIN.BIN as a bad-cluster marker.
    assert bad_chain is not None
    fat[bad_chain] = 0x0FFFFFF7

    for copy in range(fat_count):
        offset = (reserved + copy * fat_sectors) * 512
        struct.pack_into(f"<{len(fat)}I", volume, offset, *fat)
    for cluster, data in cluster_data.items():
        lba = data_start + (cluster - 2) * sectors_per_cluster
        volume[lba * 512:(lba + 1) * 512] = data

    hybrid = bytearray((start_lba + total_sectors) * 512)
    bios = (BUILD / "aunivra-bios.img").read_bytes()
    hybrid[:start_lba * 512] = bios[:start_lba * 512]
    mbr = memoryview(hybrid)[:512]
    mbr[450] = 0xEF
    struct.pack_into("<II", mbr, 454, start_lba, total_sectors)
    hybrid[start_lba * 512:] = volume
    image_path.write_bytes(hybrid)
    return image_path.name


def check(mode, qemu, ovmf, image):
    with Machine(mode, image, f"shell-{mode}", qemu, ovmf) as vm:
        vm.wait(lambda: "AUNIVRA: KEYBOARD_READY" in vm.serial())
        vm.wait(lambda: "AUNIVRA: GUI_READY" in vm.serial())
        wait_text(vm, f"shell-{mode}", "/>")

        type_command(vm, "help")
        wait_text(vm, f"shell-{mode}", "Commands:")

        type_command(vm, "pwd")
        wait_text(vm, f"shell-{mode}", "/")

        type_command(vm, "ls")
        wait_text(vm, f"shell-{mode}", "AUNIVRA/")
        type_command(vm, "cat")
        wait_text(vm, f"shell-{mode}", "usage: cat")
        type_command(vm, "cat missing")
        wait_text(vm, f"shell-{mode}", "path not found")
        type_command(vm, "cat /../../efi")
        wait_text(vm, f"shell-{mode}", "is a directory")
        type_command(vm, "cat aunivra/bigfile.txt")
        wait_text(vm, f"shell-{mode}", "output exceeds command limit")
        type_command(vm, "cat aunivra/badchain.bin")
        wait_text(vm, f"shell-{mode}", "invalid FAT chain")
        type_command(vm, "pwd")
        wait_text(vm, f"shell-{mode}", "/")

        original_column = vm.wait(lambda: column if (column := window_column(
            vm, f"shell-{mode}")) is not None else None)
        move_pointer(vm, 236, 154)
        mouse_step(vm, down=True)
        mouse_step(vm, 24, 0, True)
        mouse_step(vm, down=False)
        move_pointer(vm, 0, 0)
        moved_column = vm.wait(lambda: column if (column := window_column(
            vm, f"shell-{mode}")) is not None and column > original_column else None)
        assert moved_column > original_column

        # Clear the console from the window, then invoke Help from its button.
        move_pointer(vm, 66, 179)
        mouse_step(vm, down=True)
        mouse_step(vm, down=False)
        def was_cleared():
            screen_rows = text_rows(vm.screenshot(f"shell-{mode}"))
            return screen_rows if "/>" in screen_rows[0] and not any(
                "Commands:" in row for row in screen_rows
            ) else None
        vm.wait(was_cleared)
        move_pointer(vm, -98, 0)
        mouse_step(vm, down=True)
        mouse_step(vm, down=False)
        wait_text(vm, f"shell-{mode}", "Commands:")

        move_pointer(vm, 265, -179)
        mouse_step(vm, down=True)
        mouse_step(vm, down=False)
        vm.wait(lambda: window_column(vm, f"shell-{mode}") is None)
        move_pointer(vm, -983, -516)
        mouse_step(vm, down=True)
        mouse_step(vm, down=False)
        vm.wait(lambda: window_column(vm, f"shell-{mode}") is not None)

        if mode == "pentium2":
            type_command(vm, "run")
            wait_text(vm, f"shell-{mode}", "user programs require x86-64")
        else:
            before = vm.serial().count("AUNIVRA: USER_OUTPUT")
            type_command(vm, "run")
            vm.wait(lambda: "AUNIVRA: USER_OUTPUT AUNIVRA: USER_HELLO\n" in vm.serial()
                    and vm.serial().count("AUNIVRA: USER_OUTPUT") > before)
            vm.wait(lambda: vm.serial().count("AUNIVRA: USER_MEMORY_RECLAIMED") >= 2)
            wait_text(vm, f"shell-{mode}", "/> ")
            assert "AUNIVRA: USER_FAULT" not in vm.serial()

            before_reclaimed = vm.serial().count("AUNIVRA: USER_MEMORY_RECLAIMED")
            type_command(vm, "run aunivra/shell.elf")
            vm.wait(lambda: "Aunivra user shell\n" in user_output(vm))
            type_command(vm, "pwd")
            vm.wait(lambda: "/\n" in user_output(vm))
            type_command(vm, "cd aunivra")
            type_command(vm, "pwd")
            vm.wait(lambda: "/AUNIVRA\n" in user_output(vm).upper())
            type_command(vm, "ls")
            vm.wait(lambda: "KERNEL64.ELF\n" in user_output(vm))
            type_command(vm, "cat usernote.txt")
            vm.wait(lambda: "Aunivra user shell filesystem test\n" in user_output(vm))
            before_child = vm.serial().count("AUNIVRA: USER_MEMORY_RECLAIMED")
            type_command(vm, "run init.elf")
            vm.wait(lambda: "AUNIVRA: USER_OUTPUT AUNIVRA: USER_HELLO\n" in vm.serial())
            vm.wait(lambda: vm.serial().count("AUNIVRA: USER_MEMORY_RECLAIMED") > before_child)
            type_command(vm, "pwd")
            vm.wait(lambda: "/AUNIVRA\n" in user_output(vm).upper())
            before_faults = vm.serial().count("AUNIVRA: USER_FAULT")
            type_command(vm, "run childerr.elf")
            vm.wait(lambda: vm.serial().count("AUNIVRA: USER_FAULT") > before_faults)
            vm.wait(lambda: "run: program failed or was interrupted" in user_output(vm))
            before_interrupts = vm.serial().count("AUNIVRA: USER_PROCESS_SIGINT")
            before_reclaimed = vm.serial().count("AUNIVRA: USER_MEMORY_RECLAIMED")
            before_enters = vm.serial().count("AUNIVRA: USER_PROCESS_ENTER")
            before_failures = user_output(vm).count("run: program failed or was interrupted")
            type_command(vm, "run childwt.elf")
            vm.wait(lambda: vm.serial().count("AUNIVRA: USER_PROCESS_ENTER") > before_enters)
            vm.key("ctrl-c")
            vm.wait(lambda: vm.serial().count("AUNIVRA: USER_PROCESS_SIGINT") > before_interrupts)
            vm.wait(lambda: vm.serial().count("AUNIVRA: USER_MEMORY_RECLAIMED") > before_reclaimed)
            vm.wait(lambda: user_output(vm).count("run: program failed or was interrupted")
                    > before_failures)
            type_command(vm, "pwd")
            vm.wait(lambda: "/AUNIVRA\n" in user_output(vm).upper())
            type_command(vm, "cd ..")
            type_command(vm, "exit")
            vm.wait(lambda: vm.serial().count("AUNIVRA: USER_MEMORY_RECLAIMED") > before_reclaimed)
            wait_text(vm, f"shell-{mode}", "[program exited]")
            assert vm.serial().count("AUNIVRA: USER_FAULT") == 1
    print(f"PASS shell {mode}", flush=True)


def main():
    qemu = str(QEMU_DIR / "bin/qemu-system-x86_64.exe")
    ovmf = os.environ.get(
        "AUNIVRA_OVMF_CODE", str(QEMU_DIR / "share/qemu/edk2-x86_64-code.fd")
    )
    image = BUILD / "aunivra-hybrid.img"
    if not image.is_file():
        raise SystemExit("Build first with .\\scripts\\build-hybrid.ps1")
    fixture = build_filesystem_fixture()
    for mode in ("max", "pentium2", "uefi"):
        check(mode, qemu, ovmf, fixture)
    fat32 = build_fat32_fixture()
    for mode in ("max", "uefi"):
        check(mode, qemu, ovmf, fat32)


if __name__ == "__main__":
    main()
