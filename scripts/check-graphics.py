"""Verify buffered drawing, clipping and console scrolling in QEMU."""

import importlib.util
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("check_boot", ROOT / "scripts/check-boot.py")
check_boot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check_boot)


def pixel(screen, x, y):
    width, height, data = screen
    assert 0 <= x < width and 0 <= y < height
    start = (y * width + x) * 3
    return tuple(data[start:start + 3])


def check_fixture(vm, mode):
    log = vm.wait(lambda: "AUNIVRA: GRAPHICS_PRIMITIVES_OK" in vm.serial() and vm.serial())
    assert "AUNIVRA: GRAPHICS_FORMATS_OK" in log
    assert "AUNIVRA: GRAPHICS_MEMORY buffer=0x0000000000300000 pages=0x0000000000000300" in log
    check_boot.wait_glyph(vm, f"graphics-fixture-{mode}", 0, check_boot.prompt_row(mode), "/")
    screen = vm.screenshot(f"graphics-fixture-{mode}")
    assert screen[:2] == (1024, 768), screen[:2]
    check_boot.glyph(screen, 0, check_boot.prompt_row(mode), "/")
    for point, color in (
        ((900, 0), (255, 0, 0)),
        ((931, 15), (255, 0, 0)),
        ((932, 0), (0, 255, 0)),
        ((963, 15), (0, 255, 0)),
        ((964, 0), (0, 0, 255)),
        ((900, 16), (255, 255, 255)),
        ((901, 16), (0, 0, 0)),
        ((1023, 767), (255, 255, 0)),
        ((1019, 767), (0, 0, 0)),
    ):
        assert pixel(screen, *point) == color, (mode, point, pixel(screen, *point), color)


def main():
    qemu = Path("C:/msys64/ucrt64/bin/qemu-system-x86_64.exe")
    ovmf = Path("C:/msys64/ucrt64/share/qemu/edk2-x86_64-code.fd")
    image = "aunivra-hybrid-graphics.img"
    for mode in ("max", "pentium2", "uefi"):
        with check_boot.Machine(mode, "aunivra-hybrid.img", f"console-{mode}", qemu, ovmf) as vm:
            check_boot.check_console(vm, mode)
            assert "AUNIVRA: GRAPHICS_MEMORY buffer=0x0000000000300000" in vm.serial()
            expected_bpp = "0000000000000020" if mode == "uefi" else "0000000000000018"
            assert f"bpp=0x{expected_bpp}" in vm.serial()
        with check_boot.Machine(mode, image, f"graphics-{mode}", qemu, ovmf) as vm:
            check_fixture(vm, mode)
            assert "AUNIVRA: EXCEPTION" not in vm.serial()
            print(f"PASS framebuffer graphics {mode}", flush=True)


if __name__ == "__main__":
    main()
