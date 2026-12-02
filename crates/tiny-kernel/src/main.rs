#![no_std]
#![no_main]

use core::{arch::asm, panic::PanicInfo, ptr};

mod interrupts;
mod timer;
#[cfg(feature = "audio-pc-speaker")]
mod audio;
#[cfg(feature = "storage-ata-pio")]
mod ata_pio;
#[cfg(feature = "network-ne2000")]
mod ne2000;

core::arch::global_asm!(include_str!("traps.S"), options(att_syntax));

const VGA: *mut u16 = 0x000b_8000 as *mut u16;
const WIDTH: usize = 80;
const HEIGHT: usize = 25;
const COLOR: u16 = 0x0f00;
const LINE_CAPACITY: usize = 48;

#[cfg(feature = "storage-ata-pio")]
static mut ATA_WORDS: [u16; 256] = [0; 256];
#[cfg(feature = "network-ne2000")]
static mut NETWORK_FRAME: [u8; 1518] = [0; 1518];

struct Console {
    column: usize,
    row: usize,
}

impl Console {
    fn clear(&mut self) {
        for index in 0..WIDTH * HEIGHT {
            // SAFETY: VGA text memory is a device aperture, not ordinary RAM.
            unsafe { ptr::write_volatile(VGA.add(index), COLOR | u16::from(b' ')) };
        }
        self.column = 0;
        self.row = 0;
    }

    fn put(&mut self, byte: u8) {
        if byte == b'\r' {
            self.column = 0;
            return;
        }
        if byte == b'\n' {
            self.newline();
            return;
        }
        if self.column >= WIDTH {
            self.newline();
        }
        let index = self.row * WIDTH + self.column;
        // SAFETY: row and column are bounded by this console's dimensions.
        unsafe { ptr::write_volatile(VGA.add(index), COLOR | u16::from(byte)) };
        self.column += 1;
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.put(byte);
        }
    }

    fn newline(&mut self) {
        self.column = 0;
        if self.row + 1 < HEIGHT {
            self.row += 1;
        } else {
            for row in 1..HEIGHT {
                for column in 0..WIDTH {
                    // SAFETY: source and destination stay in VGA text memory.
                    unsafe {
                        let value = ptr::read_volatile(VGA.add(row * WIDTH + column));
                        ptr::write_volatile(VGA.add((row - 1) * WIDTH + column), value);
                    }
                }
            }
            for column in 0..WIDTH {
                // SAFETY: the final row is inside the VGA text aperture.
                unsafe {
                    ptr::write_volatile(
                        VGA.add((HEIGHT - 1) * WIDTH + column),
                        COLOR | u16::from(b' '),
                    );
                }
            }
        }
    }

    fn backspace(&mut self) {
        if self.column == 0 && self.row == 0 {
            return;
        }
        if self.column == 0 {
            self.row -= 1;
            self.column = WIDTH;
        }
        self.column -= 1;
        let index = self.row * WIDTH + self.column;
        // SAFETY: row and column stay within the console dimensions.
        unsafe { ptr::write_volatile(VGA.add(index), COLOR | u16::from(b' ')) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    // The BIOS loader enters protected mode with a flat map, interrupts
    // masked and a stack in the final 2 KiB of the 32 KiB address range.
    unsafe { asm!("cli", options(nomem, nostack)) };
    interrupts::install();
    timer::initialize();
    unsafe { asm!("sti", options(nomem, nostack)) };
    let mut console = Console { column: 0, row: 0 };
    console.clear();
    console.write(b"AUNIVRA tiny kernel\n32 KiB RAM profile\nType help for commands.\n");
    command_loop(&mut console)
}

fn command_loop(console: &mut Console) -> ! {
    let mut line = [0u8; LINE_CAPACITY];
    loop {
        console.write(b"> ");
        let mut length = 0;
        loop {
            let Some(scan) = poll_scancode() else {
                continue;
            };
            if scan & 0x80 != 0 {
                continue;
            }
            if scan == 0x1c {
                console.newline();
                dispatch(console, &line[..length]);
                break;
            }
            if scan == 0x0e {
                if length != 0 {
                    length -= 1;
                    console.backspace();
                }
                continue;
            }
            if let Some(byte) = key_ascii(scan) {
                if length < LINE_CAPACITY {
                    line[length] = byte;
                    length += 1;
                    console.put(byte);
                }
            }
        }
    }
}

fn dispatch(console: &mut Console, command: &[u8]) {
    if command.is_empty() {
        return;
    }
    if equals(command, b"help") {
        console.write(b"help version mem uptime");
        #[cfg(feature = "audio-pc-speaker")]
        console.write(b" beep");
        #[cfg(feature = "storage-ata-pio")]
        console.write(b" disk readsector");
        #[cfg(feature = "network-ne2000")]
        console.write(b" net netpoll");
        console.write(b" clear reboot\n");
    } else if equals(command, b"version") {
        console.write(b"Aunivra tiny x86 BIOS kernel\n");
    } else if equals(command, b"mem") {
        let conventional_kib = unsafe { ptr::read_volatile(0x0413 as *const u16) };
        console.write(b"BIOS conventional memory: ");
        write_decimal(console, u32::from(conventional_kib));
        console.write(b" KiB\n");
    } else if equals(command, b"uptime") {
        console.write(b"Uptime: ");
        write_decimal(console, timer::ticks() / timer::TICKS_PER_SECOND);
        console.write(b" seconds\n");
    } else if equals(command, b"beep") {
        #[cfg(feature = "audio-pc-speaker")]
        audio::beep(console);
        #[cfg(not(feature = "audio-pc-speaker"))]
        console.write(b"audio is disabled in this build\n");
    } else if equals(command, b"disk") {
        #[cfg(feature = "storage-ata-pio")]
        disk_info(console);
        #[cfg(not(feature = "storage-ata-pio"))]
        console.write(b"ATA PIO is disabled in this build\n");
    } else if command.starts_with(b"readsector ") {
        #[cfg(feature = "storage-ata-pio")]
        read_sector_command(console, &command[11..]);
        #[cfg(not(feature = "storage-ata-pio"))]
        console.write(b"ATA PIO is disabled in this build\n");
    } else if equals(command, b"net") {
        #[cfg(feature = "network-ne2000")]
        network_info(console);
        #[cfg(not(feature = "network-ne2000"))]
        console.write(b"NE2000 networking is disabled in this build\n");
    } else if equals(command, b"netpoll") {
        #[cfg(feature = "network-ne2000")]
        network_poll(console);
        #[cfg(not(feature = "network-ne2000"))]
        console.write(b"NE2000 networking is disabled in this build\n");
    } else if equals(command, b"clear") {
        console.clear();
    } else if equals(command, b"reboot") {
        unsafe { outb(0x64, 0xfe) };
        loop {
            unsafe { asm!("cli; hlt", options(nomem, nostack)) };
        }
    } else {
        console.write(b"unknown command; type help\n");
    }
}

fn equals(left: &[u8], right: &[u8]) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn poll_scancode() -> Option<u8> {
    if unsafe { inb(0x64) } & 1 == 0 {
        return None;
    }
    Some(unsafe { inb(0x60) })
}

fn key_ascii(code: u8) -> Option<u8> {
    Some(match code {
        0x02 => b'1', 0x03 => b'2', 0x04 => b'3', 0x05 => b'4', 0x06 => b'5',
        0x07 => b'6', 0x08 => b'7', 0x09 => b'8', 0x0a => b'9', 0x0b => b'0',
        0x10 => b'q', 0x11 => b'w', 0x12 => b'e', 0x13 => b'r', 0x14 => b't',
        0x15 => b'y', 0x16 => b'u', 0x17 => b'i', 0x18 => b'o', 0x19 => b'p',
        0x1e => b'a', 0x1f => b's', 0x20 => b'd', 0x21 => b'f', 0x22 => b'g',
        0x23 => b'h', 0x24 => b'j', 0x25 => b'k', 0x26 => b'l',
        0x2c => b'z', 0x2d => b'x', 0x2e => b'c', 0x2f => b'v', 0x30 => b'b',
        0x31 => b'n', 0x32 => b'm', 0x39 => b' ',
        _ => return None,
    })
}

fn write_decimal(console: &mut Console, value: u32) {
    let mut digits = [0u8; 10];
    let mut number = value;
    let mut length = 0;
    loop {
        digits[length] = b'0' + (number % 10) as u8;
        length += 1;
        number /= 10;
        if number == 0 {
            break;
        }
    }
    while length != 0 {
        length -= 1;
        console.put(digits[length]);
    }
}

unsafe fn outb(port: u16, value: u8) {
    // SAFETY: callers use fixed legacy PC hardware ports while running at CPL0.
    unsafe { asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags)) };
}

unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    // SAFETY: callers read fixed legacy PC hardware ports while running at CPL0.
    unsafe { asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags)) };
    value
}

#[allow(dead_code)] // Used by optional polling PIO device drivers.
unsafe fn outw(port: u16, value: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags)) };
}

unsafe fn inw(port: u16) -> u16 {
    let value: u16;
    unsafe { asm!("in ax, dx", in("dx") port, out("ax") value, options(nomem, nostack, preserves_flags)) };
    value
}

#[cfg(feature = "storage-ata-pio")]
fn disk_info(console: &mut Console) {
    let words = unsafe { &mut *ptr::addr_of_mut!(ATA_WORDS) };
    match ata_pio::identify(words) {
        Ok(sectors) => {
            console.write(b"Primary ATA master: ");
            write_decimal(console, sectors);
            console.write(b" LBA28 sectors\n");
        }
        Err(error) => {
            console.write(b"ATA identify failed: ");
            write_ata_error(console, error);
            console.newline();
        }
    }
}

#[cfg(feature = "storage-ata-pio")]
fn read_sector_command(console: &mut Console, digits: &[u8]) {
    let Some(lba) = parse_decimal(digits) else {
        console.write(b"usage: readsector LBA\n");
        return;
    };
    let words = unsafe { &mut *ptr::addr_of_mut!(ATA_WORDS) };
    match ata_pio::read_sector(lba, words) {
        Ok(()) => {
            console.write(b"sector ");
            write_decimal(console, lba);
            console.write(b" first 16 bytes: ");
            for word in &words[..8] {
                write_hex_byte(console, *word as u8);
                write_hex_byte(console, (*word >> 8) as u8);
                console.put(b' ');
            }
            console.newline();
        }
        Err(error) => {
            console.write(b"sector read failed: ");
            write_ata_error(console, error);
            console.newline();
        }
    }
}

#[cfg(feature = "storage-ata-pio")]
fn write_ata_error(console: &mut Console, error: ata_pio::Error) {
    match error {
        ata_pio::Error::NoDevice => console.write(b"no primary master"),
        ata_pio::Error::Timeout => console.write(b"timeout"),
        ata_pio::Error::DeviceFault => console.write(b"device fault"),
        ata_pio::Error::DeviceError(code) => {
            console.write(b"device error ");
            write_hex_byte(console, code);
        }
        ata_pio::Error::Unsupported => console.write(b"unsupported device"),
        ata_pio::Error::OutOfRange => console.write(b"LBA28 out of range"),
    }
}

#[cfg(feature = "network-ne2000")]
fn network_info(console: &mut Console) {
    match ne2000::initialize() {
        Ok(mac) => {
            console.write(b"NE2000 at 0x300, MAC ");
            for byte in mac {
                write_hex_byte(console, byte);
                console.put(b':');
            }
            console.backspace();
            console.newline();
        }
        Err(_) => console.write(b"NE2000 not found or init failed\n"),
    }
}

#[cfg(feature = "network-ne2000")]
fn network_poll(console: &mut Console) {
    let frame = unsafe { &mut *ptr::addr_of_mut!(NETWORK_FRAME) };
    match ne2000::receive_frame(frame) {
        Ok(Some(length)) => {
            console.write(b"received Ethernet frame: ");
            write_decimal(console, length as u32);
            console.write(b" bytes, type ");
            write_hex_byte(console, frame[12]);
            write_hex_byte(console, frame[13]);
            console.newline();
        }
        Ok(None) => console.write(b"receive ring empty\n"),
        Err(_) => console.write(b"NE2000 receive error\n"),
    }
}

fn parse_decimal(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0u32;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
    }
    Some(value)
}

fn write_hex_byte(console: &mut Console, value: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    console.put(HEX[(value >> 4) as usize]);
    console.put(HEX[(value & 0x0f) as usize]);
}

#[unsafe(no_mangle)]
pub extern "C" fn tiny_exception(vector: u32, error: u32) -> ! {
    unsafe { asm!("cli", options(nomem, nostack)) };
    let mut console = Console { column: 0, row: 0 };
    console.write(b"FATAL CPU EXCEPTION ");
    write_decimal(&mut console, vector);
    console.write(b" error ");
    write_decimal(&mut console, error);
    console.newline();
    halt_forever()
}

fn halt_forever() -> ! {
    loop {
        unsafe { asm!("cli; hlt", options(nomem, nostack)) };
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    unsafe { asm!("cli", options(nomem, nostack)) };
    let mut console = Console { column: 0, row: 0 };
    console.write(b"KERNEL PANIC\n");
    loop {
        unsafe { asm!("cli; hlt", options(nomem, nostack)) };
    }
}
