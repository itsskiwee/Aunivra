#![no_std]
#![no_main]

const _: &str = include_str!("../linker.ld");

use aunivra_boot_protocol::{INPUT_EVENT_KEY, INPUT_KEY_EXTENDED, INPUT_KEY_PRESSED, InputEvent};
use aunivra_user_sdk as sdk;
use core::{arch::asm, panic::PanicInfo, ptr};

const LINE_CAPACITY: usize = 128;
const OUTPUT_CAPACITY: usize = 2048;
const EVENT_EMPTY: u64 = 1;
const EVENT_NONE: u64 = 2;
const COMMAND_LIST: u64 = 3;
const COMMAND_READ: u64 = 4;
const COMMAND_IS_DIRECTORY: u64 = 5;
const COMMAND_CLEAR: u64 = 6;
const COMMAND_BACKSPACE: u64 = 7;
const COMMAND_RUN: u64 = 8;

static mut EVENT: InputEvent = InputEvent {
    kind: 0,
    flags: 0,
    code: 0,
    character: 0,
    dx: 0,
    dy: 0,
    buttons: 0,
};
static mut OUTPUT: [u8; OUTPUT_CAPACITY] = [0; OUTPUT_CAPACITY];
static mut PATH: [u8; LINE_CAPACITY] = [0; LINE_CAPACITY];
const INITIAL_CWD: [u8; LINE_CAPACITY] = {
    let mut cwd = [0; LINE_CAPACITY];
    cwd[0] = b'/';
    cwd
};
static mut CWD: [u8; LINE_CAPACITY] = INITIAL_CWD;
static mut CWD_LENGTH: usize = 1;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    write(b"Aunivra user shell\nType help for commands.\n");
    let mut line = [0u8; LINE_CAPACITY];
    let mut length = 0usize;
    prompt();
    loop {
        let event = match poll_event() {
            Ok(event) => event,
            Err(EVENT_EMPTY) => continue,
            Err(EVENT_NONE) => {
                write(b"keyboard unavailable\n");
                continue;
            }
            Err(_) => continue,
        };
        if event.kind != INPUT_EVENT_KEY
            || event.flags & INPUT_KEY_PRESSED == 0
            || event.flags & INPUT_KEY_EXTENDED != 0
        {
            continue;
        }
        if event.code == 0x1c {
            write(b"\n");
            if execute(&line[..length]) {
                exit(0);
            }
            length = 0;
            prompt();
        } else if event.code == 0x0e {
            if length > 0 {
                length -= 1;
                syscall(COMMAND_BACKSPACE, 0, 0, 0, 0);
            }
        } else if let Ok(character) = u8::try_from(event.character)
            && (character.is_ascii_graphic() || character == b' ')
            && length + 1 < LINE_CAPACITY
        {
            line[length] = character;
            length += 1;
            write_byte(character);
        }
    }
}

fn execute(line: &[u8]) -> bool {
    let line = trim(line);
    if line.is_empty() {
        return false;
    }
    let split = line
        .iter()
        .position(|byte| *byte == b' ')
        .unwrap_or(line.len());
    let command = &line[..split];
    let argument = trim(&line[split..]);
    if equals(command, b"help") {
        write(b"help pwd ls cd cat run echo clear version exit\n");
    } else if equals(command, b"exit") {
        write(b"returning to the kernel shell\n");
        return true;
    } else if equals(command, b"clear") {
        syscall(COMMAND_CLEAR, 0, 0, 0, 0);
    } else if equals(command, b"run") {
        if argument.is_empty() {
            write(b"usage: run <program> [arguments...]\n");
        } else if let Ok(arguments) = core::str::from_utf8(argument) {
            let mut words = [""; 16];
            let mut count = 0;
            for word in arguments.split_ascii_whitespace() {
                if count == words.len() {
                    write(b"run: too many arguments\n");
                    return false;
                }
                words[count] = word;
                count += 1;
            }
            if count == 0 {
                return false;
            }
            if let Some(path_length) = resolve_path(words[0].as_bytes()) {
                let path = unsafe { &*ptr::addr_of!(PATH) };
                let status = if count == 1 {
                    syscall(COMMAND_RUN, path.as_ptr() as u64, path_length as u64, 0, 0)
                } else {
                    let child = sdk::spawn_with(&path[..path_length], &words[..count], &[]);
                    if child == sdk::ERROR {
                        sdk::ERROR
                    } else {
                        sdk::wait(child)
                    }
                };
                if status == 0 {
                    write(b"[program exited]\n");
                } else {
                    write(b"run: program failed or was interrupted\n");
                }
            } else {
                write(b"run: invalid path\n");
            }
        } else {
            write(b"run: invalid path\n");
        }
    } else if equals(command, b"version") || equals(command, b"ver") {
        write(b"Aunivra OS user shell\n");
    } else if equals(command, b"pwd") {
        let cwd_len = unsafe { CWD_LENGTH };
        let cwd = unsafe { &*ptr::addr_of!(CWD) };
        write(&cwd[..cwd_len]);
        write(b"\n");
    } else if equals(command, b"echo") {
        write(argument);
        write(b"\n");
    } else if equals(command, b"ls") {
        let path = resolve_path(if argument.is_empty() { b"." } else { argument });
        match path {
            Some(length) => {
                let path = unsafe { &*ptr::addr_of!(PATH) };
                let output = ptr::addr_of_mut!(OUTPUT).cast::<u8>();
                let result = syscall(
                    COMMAND_LIST,
                    path.as_ptr() as u64,
                    length as u64,
                    output as u64,
                    OUTPUT_CAPACITY as u64,
                );
                if result <= OUTPUT_CAPACITY as u64 {
                    write(&unsafe { &*ptr::addr_of!(OUTPUT) }[..result as usize]);
                } else {
                    write(b"ls: path unavailable or listing too large\n");
                }
            }
            None => write(b"ls: invalid path\n"),
        }
    } else if equals(command, b"cd") {
        let path = resolve_path(if argument.is_empty() { b"/" } else { argument });
        match path {
            Some(length) => {
                let path = unsafe { &*ptr::addr_of!(PATH) };
                let result = syscall(
                    COMMAND_IS_DIRECTORY,
                    path.as_ptr() as u64,
                    length as u64,
                    0,
                    0,
                );
                if result == 0 {
                    let cwd = unsafe { &mut *ptr::addr_of_mut!(CWD) };
                    cwd[..length].copy_from_slice(&path[..length]);
                    cwd[length] = 0;
                    unsafe { CWD_LENGTH = length };
                } else {
                    write(b"cd: directory unavailable\n");
                }
            }
            None => write(b"cd: invalid path\n"),
        }
    } else if equals(command, b"cat") {
        if argument.is_empty() {
            write(b"usage: cat <file>\n");
        } else {
            let path_length = resolve_path(argument);
            if let Some(path_length) = path_length {
                let path = unsafe { &*ptr::addr_of!(PATH) };
                let output = ptr::addr_of_mut!(OUTPUT).cast::<u8>();
                let result = syscall(
                    COMMAND_READ,
                    path.as_ptr() as u64,
                    path_length as u64,
                    output as u64,
                    OUTPUT_CAPACITY as u64,
                );
                if result <= OUTPUT_CAPACITY as u64 {
                    write(&unsafe { &*ptr::addr_of!(OUTPUT) }[..result as usize]);
                    if result != 0 {
                        write(b"\n");
                    }
                } else {
                    write(b"cat: file unavailable, invalid or too large\n");
                }
            } else {
                write(b"cat: invalid path\n");
            }
        }
    } else {
        write(b"command not found\n");
    }
    false
}

fn resolve_path(input: &[u8]) -> Option<usize> {
    let mut parts: [[u8; 12]; 12] = [[0; 12]; 12];
    let mut lengths = [0usize; 12];
    let mut count = 0usize;
    let absolute = input.first() == Some(&b'/');
    if !absolute {
        let cwd_len = unsafe { CWD_LENGTH };
        let cwd = unsafe { &*ptr::addr_of!(CWD) };
        for part in cwd[..cwd_len]
            .split(|byte| *byte == b'/')
            .filter(|part| !part.is_empty())
        {
            push_part(&mut parts, &mut lengths, &mut count, part)?;
        }
    }
    for part in input
        .split(|byte| *byte == b'/')
        .filter(|part| !part.is_empty())
    {
        if part == b"." {
            continue;
        }
        if part == b".." {
            count = count.saturating_sub(1);
        } else {
            push_part(&mut parts, &mut lengths, &mut count, part)?;
        }
    }
    let output = unsafe { &mut *ptr::addr_of_mut!(PATH) };
    output.fill(0);
    output[0] = b'/';
    let mut used = 1usize;
    for index in 0..count {
        if used > 1 {
            if used >= output.len() - 1 {
                return None;
            }
            output[used] = b'/';
            used += 1;
        }
        let end = used.checked_add(lengths[index])?;
        if end >= output.len() {
            return None;
        }
        output[used..end].copy_from_slice(&parts[index][..lengths[index]]);
        used = end;
    }
    Some(used)
}

fn push_part(
    parts: &mut [[u8; 12]; 12],
    lengths: &mut [usize; 12],
    count: &mut usize,
    part: &[u8],
) -> Option<()> {
    if part.is_empty() || part.len() > 12 || !part.is_ascii() || *count == parts.len() {
        return None;
    }
    parts[*count][..part.len()].copy_from_slice(part);
    lengths[*count] = part.len();
    *count += 1;
    Some(())
}

fn poll_event() -> Result<InputEvent, u64> {
    let event = ptr::addr_of_mut!(EVENT);
    let result = syscall(COMMAND_POLL_EVENT, event as u64, 0, 0, 0);
    if result == 0 {
        Ok(unsafe { ptr::read_volatile(event) })
    } else {
        Err(result)
    }
}

const COMMAND_POLL_EVENT: u64 = 2;

fn prompt() {
    let length = unsafe { CWD_LENGTH };
    let cwd = unsafe { &*ptr::addr_of!(CWD) };
    write(&cwd[..length]);
    write(b"> ");
}

fn write(bytes: &[u8]) {
    let mut offset = 0;
    while offset < bytes.len() {
        let length = (bytes.len() - offset).min(1024);
        let _ = syscall(1, bytes[offset..].as_ptr() as u64, length as u64, 0, 0);
        offset += length;
    }
}

fn write_byte(byte: u8) {
    let buffer = [byte];
    write(&buffer);
}

fn trim(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(start, |index| index + 1);
    &bytes[start..end]
}

fn equals(left: &[u8], right: &[u8]) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn syscall(number: u64, first: u64, second: u64, third: u64, fourth: u64) -> u64 {
    let mut result = number;
    // SAFETY: the kernel validates user pointers and implements this stable
    // interrupt ABI; each pointer passed here refers to a user-mapped object.
    unsafe {
        asm!(
            "int 0x80",
            inlateout("rax") result,
            in("rdi") first,
            in("rsi") second,
            in("rdx") third,
            in("rcx") fourth,
        );
    }
    result
}

fn exit(status: u64) -> ! {
    let _ = syscall(0, status, 0, 0, 0);
    loop {
        core::hint::spin_loop();
    }
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(1)
}
