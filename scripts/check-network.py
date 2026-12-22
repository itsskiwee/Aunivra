"""Exercise VirtIO Ethernet, ARP, DHCP, DNS, UDP and TCP against local peers."""
import importlib.util
import argparse
import os
from pathlib import Path
import queue
import socket
import subprocess
import sys
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("scheduler_checks", ROOT / "scripts/check-scheduler.py")
checks = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = checks
spec.loader.exec_module(checks)


def kernel(loss=False):
    command = ["cargo", "rustc", "--release", "-p", "aunivra-kernel",
               "--target", "x86_64-unknown-none"]
    if loss:
        command += ["--features", "test-net-loss"]
    subprocess.run([*command, "--", "-C", "relocation-model=static", "-C",
                    "link-arg=-Tcrates/kernel/linker.ld"], cwd=ROOT, check=True)


def build(port, loss):
    subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                    "scripts/build-hybrid.ps1"], cwd=ROOT, check=True)
    env = dict(os.environ, AUNIVRA_NET_TEST_PORT=str(port))
    target = "target/x86_64-unknown-none/release/"
    subprocess.run(["cargo", "rustc", "--release", "-p", "aunivra-scheduler-test",
                    "--bin", "scheduler-network", "--target", "x86_64-unknown-none", "--",
                    "-C", "relocation-model=static", "-C", "link-arg=-Tcrates/scheduler-test/linker.ld"],
                   cwd=ROOT, env=env, check=True)
    image = "aunivra-network-loss.img" if loss else "aunivra-network-test.img"
    try:
        if loss:
            kernel(True)
        subprocess.run([sys.executable, "scripts/pack-hybrid.py", "--loader", target + "aunivra-loader-bios",
                        "--kernel64", target + "aunivra-kernel", "--kernel32", "target/i686-aunivra/release/aunivra-kernel",
                        "--uefi-loader", "target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi",
                        "--kernel-elf", target + "aunivra-kernel", "--user-elf", target + "scheduler-network",
                        "--extra-file", "NET.ELF=" + target + "aunivra-net",
                        "--output", "build/" + image], cwd=ROOT, check=True)
    finally:
        if loss:
            kernel()
    return image


def echo_udp(sock, errors):
    try:
        data, address = sock.recvfrom(2048)
        if data != b"udp-network":
            raise OSError("Unexpected UDP payload")
        sock.sendto(data, address)
        query, address = sock.recvfrom(2048)
        if len(query) < 17 or not query.endswith(b"\x00\x00\x01\x00\x01"):
            raise OSError("Invalid DNS query")
        answer = (query[:2] + b"\x81\x80\x00\x01\x00\x01\x00\x00\x00\x00" + query[12:]
                  + b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x3c\x00\x04\xc0\x00\x02\x01")
        sock.sendto(answer, address)
    except OSError as error:
        errors.put(error)


def echo_tcp(sock, errors):
    try:
        connection, _ = sock.accept()
        with connection:
            connection.settimeout(60)
            data = b""
            while len(data) < 11:
                part = connection.recv(11 - len(data))
                if not part:
                    raise OSError("TCP connection closed early")
                data += part
            connection.sendall(data)
    except OSError as error:
        errors.put(error)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--loss", action="store_true", help="drop the first TCP SYN and data segment in the guest")
    loss = parser.parse_args().loss
    errors = queue.Queue()
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as tcp, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
        tcp.bind(("127.0.0.1", 0))
        port = tcp.getsockname()[1]
        udp.bind(("127.0.0.1", port))
        tcp.listen(1)
        tcp.settimeout(90)
        udp.settimeout(90)
        image = build(port, loss)
        for mode in ("max", "uefi"):
            threads = [threading.Thread(target=echo_udp, args=(udp, errors), daemon=True),
                       threading.Thread(target=echo_tcp, args=(tcp, errors), daemon=True)]
            for thread in threads:
                thread.start()
            with checks.boot.Machine(mode, image, f"network-{mode}-{os.getpid()}",
                                     checks.QEMU, checks.OVMF, memory_mb=128, network=True) as vm:
                deadline = time.monotonic() + 90
                while time.monotonic() < deadline and vm.process.poll() is None:
                    log = vm.serial()
                    if "NET_FAIL" in log or "AUNIVRA: PANIC" in log or "USER_MEMORY_LEAK" in log:
                        raise AssertionError(log[-5000:])
                    if "NET_TEST_PASS" in log and "USER_MEMORY_RECLAIMED" in log:
                        output = log.replace("AUNIVRA: USER_OUTPUT ", "")
                        assert all(marker in output for marker in ("VIRTIO_NET_READY", "address 10.0.2.15", "192.0.2.1",
                                                                    "rx packets ", "tx packets ", "configured 1",
                                                                    "gateway 10.0.2.2", "pending packets ")), log[-5000:]
                        if loss:
                            assert "TEST_NET_DROP_SYN" in log and "TEST_NET_DROP_DATA" in log, log[-5000:]
                        break
                    time.sleep(0.05)
                else:
                    raise AssertionError(vm.serial()[-5000:])
            for thread in threads:
                thread.join(timeout=2)
            if not errors.empty():
                raise errors.get()
            if any(thread.is_alive() for thread in threads):
                raise AssertionError("Echo server did not finish")
            print(f"PASS {mode}: VirtIO Ethernet, ARP, DHCP, DNS, UDP and TCP")


if __name__ == "__main__":
    main()
