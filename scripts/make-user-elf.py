#!/usr/bin/env python3
"""Build the tiny ET_EXEC used for the first ring-3 smoke program."""
import argparse
import struct
from pathlib import Path

BASE = 0x00400000
PAGE = 0x1000
MESSAGE = b"AUNIVRA: USER_HELLO\n"


def build(fault: bool = False, kernel_read: bool = False, code_write: bool = False,
          bad_magic: bool = False, truncated: bool = False, oversized: bool = False,
          event_kind: str | None = None, poll_status: str | None = None,
          event_code: int | None = None) -> bytes:
    # int 0x80 ABI: eax=1 writes (rdi=address, rsi=length); eax=0 exits (rdi=status).
    message_address = BASE + PAGE + 128
    if event_kind:
        event_address = BASE + PAGE * 2
        expected_kind = {"key": 1, "pointer": 2}[event_kind]
        message = f"AUNIVRA: USER_{event_kind.upper()}_EVENT_OK\n".encode()
        message_address = BASE + PAGE + 128
        code = bytearray(
            b"\xbf" + struct.pack("<I", event_address)  # mov edi, event buffer
            + b"\xb8\x02\x00\x00\x00"               # poll_event syscall
            + b"\xcd\x80\x48\x85\xc0"               # poll; test result
        )
        empty_branch = len(code)
        code += b"\x75\x00"  # retry if no event was returned
        def load_event_word(address: int) -> None:
            instruction = len(code)
            relative = address - (BASE + PAGE + instruction + 6)
            code.extend(b"\x8b\x05" + struct.pack("<i", relative))

        load_event_word(event_address)  # read event.kind
        code += b"\x3d" + struct.pack("<I", expected_kind)  # cmp eax, expected kind
        kind_branch = len(code)
        code += b"\x75\x00"  # ignore other event kinds
        if event_code is not None:
            load_event_word(event_address + 8)  # event.code
            code += b"\x3d" + struct.pack("<I", event_code)
            code_branch = len(code)
            code += b"\x75\x00"  # ignore other keys
        if event_kind == "pointer":
            load_event_word(event_address + 16)  # event.dx
            code += b"\x85\xc0"  # require relative movement
            dx_branch = len(code)
            code += b"\x74\x00"
            load_event_word(event_address + 24)  # event.buttons
            code += b"\x85\xc0"  # require a pressed button
            button_branch = len(code)
            code += b"\x74\x00"
        branches = [empty_branch, kind_branch]
        if event_code is not None:
            branches.append(code_branch)
        for branch in branches:
            code[branch + 1] = (-(branch + 2)) & 0xff
        if event_kind == "pointer":
            code[dx_branch + 1] = (-(dx_branch + 2)) & 0xff
            code[button_branch + 1] = (-(button_branch + 2)) & 0xff
        code += (
            b"\xb8\x01\x00\x00\x00"               # write completion marker
            + b"\xbf" + struct.pack("<I", message_address)
            + b"\xbe" + struct.pack("<I", len(message))
            + b"\xcd\x80"
        )
        code = bytes(code)
    elif poll_status:
        expected_status = {"empty": 1, "no-device": 2, "bad-pointer": -1}[poll_status]
        message = f"AUNIVRA: USER_{poll_status.upper().replace('-', '_')}_OK\n".encode()
        message_address = BASE + PAGE + 128
        event_address = (BASE + 0x800000 if poll_status == "bad-pointer"
                         else BASE + PAGE * 2)
        code = bytearray(
            b"\xbf" + struct.pack("<I", event_address)
            + b"\xb8\x02\x00\x00\x00\xcd\x80"
            + b"\x48\x83\xf8" + bytes([expected_status & 0xff])
        )
        success_branch = len(code)
        code += b"\x74\x00"
        code += b"\xbf\x01\x00\x00\x00\xb8\x00\x00\x00\x00\xcd\x80"
        code[success_branch + 1] = (len(code) - (success_branch + 2)) & 0xff
        code += (
            b"\xb8\x01\x00\x00\x00"
            + b"\xbf" + struct.pack("<I", message_address)
            + b"\xbe" + struct.pack("<I", len(message))
            + b"\xcd\x80\xb8\x00\x00\x00\x00\x31\xff\xcd\x80\x0f\x0b"
        )
    else:
        message = MESSAGE
        code = (
            b"\xb8\x01\x00\x00\x00"             # mov eax, 1
            + b"\xbf" + struct.pack("<I", message_address)
            + b"\xbe" + struct.pack("<I", len(message))
            + b"\xcd\x80"
        )
    if fault:
        code += b"\x31\xc9\x31\xd2\x31\xc0\xf7\xf1"  # xor ecx,ecx; div ecx
    if kernel_read:
        code += b"\x48\xb8\x00\x00\x00\x80\xff\xff\xff\xff\x48\x8b\x00"  # mov rax, kernel; read [rax]
    if code_write:
        code += b"\x48\xb8" + struct.pack("<Q", message_address) + b"\xc6\x00\x41"  # write RX text
    code += (
        b"\xb8\x00\x00\x00\x00"             # mov eax, 0
        + b"\x31\xff\xcd\x80\x0f\x0b"
    )
    payload = code.ljust(128, b"\x90") + message
    ident = b"\x7fELF" + bytes([2, 1, 1, 0]) + bytes(8)
    header = struct.pack("<16sHHIQQQIHHHHHH", ident, 2, 62, 1, BASE + PAGE,
                         64, 0, 0, 64, 56,
                         2 if event_kind or poll_status in ("empty", "no-device") else 1,
                         0, 0, 0)
    program = struct.pack("<IIQQQQQQ", 1, 5, PAGE, BASE + PAGE, BASE + PAGE,
                          len(payload), len(payload), PAGE)
    data = header + program
    if event_kind or poll_status in ("empty", "no-device"):
        data += struct.pack("<IIQQQQQQ", 1, 6, PAGE * 2, BASE + PAGE * 2,
                            BASE + PAGE * 2, 0, PAGE, PAGE)
    data += bytes(PAGE - len(data)) + payload
    if event_kind or poll_status in ("empty", "no-device"):
        data = data.ljust(PAGE * 2, b"\0")
    if bad_magic:
        data = b"BAD!" + data[4:]
    if truncated:
        data = data[:32]
    if oversized:
        data = data.ljust(64 * 1024 + 1, b"\0")
    return data


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--fault", action="store_true", help="trigger a user divide error after writing")
    parser.add_argument("--kernel-read", action="store_true", help="attempt a supervisor-only kernel read")
    parser.add_argument("--code-write", action="store_true", help="attempt to write the read-only executable segment")
    parser.add_argument("--bad-magic", action="store_true")
    parser.add_argument("--truncated", action="store_true")
    parser.add_argument("--oversized", action="store_true")
    parser.add_argument("--poll-event", action="store_true", help="wait for one input event and report success")
    parser.add_argument("--poll-event-kind", choices=("key", "pointer"),
                        help="wait for a key or pointer event through syscall 2")
    parser.add_argument("--poll-event-code", type=lambda value: int(value, 0),
                        help="accept only this key scan code in an event fixture")
    parser.add_argument("--poll-status", choices=("empty", "no-device", "bad-pointer"),
                        help="assert a syscall 2 empty, unavailable, or invalid-buffer result")
    args = parser.parse_args()
    if sum(bool(value) for value in (args.poll_event, args.poll_event_kind,
                                     args.poll_status)) > 1:
        parser.error("choose only one input polling fixture mode")
    if args.poll_event_code is not None and args.poll_event_kind != "key":
        parser.error("--poll-event-code requires --poll-event-kind key")
    event_kind = args.poll_event_kind or ("key" if args.poll_event else None)
    data = build(args.fault, args.kernel_read, args.code_write,
                 args.bad_magic, args.truncated, args.oversized, event_kind,
                 args.poll_status, args.poll_event_code)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_bytes(data)
    print(f"User ELF: {args.output} ({len(data)} bytes)")


if __name__ == "__main__":
    main()
