//! Shared 8042 output register, IRQ1/IRQ12 dispatch, and foreground input queue.

use super::{interrupt_controller, keyboard, mouse};
use aunivra_x86_io::{inb, outb};
use core::{arch::asm, ptr};

const DATA: u16 = 0x60;
const STATUS: u16 = 0x64;
const OUTPUT_FULL: u8 = 1;
const INPUT_FULL: u8 = 2;
const AUX: u8 = 1 << 5;
const TIMEOUT: u8 = 1 << 6;
const PARITY: u8 = 1 << 7;
const WAIT_LIMIT: usize = 100_000;

// Controller configuration byte (read with 0x20, written with 0x60).
const KEYBOARD_IRQ_ENABLE: u8 = 1;
const MOUSE_IRQ_ENABLE: u8 = 2;
const DISABLE_KEYBOARD: u8 = 1 << 4;
const DISABLE_MOUSE: u8 = 1 << 5;
const TRANSLATE: u8 = 1 << 6;

#[derive(Clone, Copy)]
pub enum Event {
    Key(keyboard::KeyEvent),
    Pointer(mouse::PointerEvent),
}

#[derive(Clone, Copy)]
pub enum Error {
    ControllerLost,
    KeyboardData,
    MouseData,
    KeyboardOverflow,
    MouseOverflow,
    #[allow(dead_code)] // Consumed by the user-mode syscall path.
    NoDevice,
}

const ERRORS: [Error; 5] = [
    Error::ControllerLost,
    Error::KeyboardData,
    Error::MouseData,
    Error::KeyboardOverflow,
    Error::MouseOverflow,
];

const CAPACITY: usize = 15;
struct Input {
    keyboard: keyboard::Decoder,
    mouse: mouse::Decoder,
    events: [Option<Event>; CAPACITY],
    head: usize,
    len: usize,
    errors: u8,
}

impl Input {
    const fn new() -> Self {
        Self {
            keyboard: keyboard::Decoder::new(),
            mouse: mouse::Decoder::new(),
            events: [None; CAPACITY],
            head: 0,
            len: 0,
            errors: 0,
        }
    }

    fn report(&mut self, error: Error) {
        self.errors |= 1 << error as u8;
    }

    /// Returns true for Ctrl+C, which the IRQ path uses to stop a user process.
    fn receive(&mut self, status: u8, byte: u8) -> bool {
        let aux = status & AUX != 0;
        if status & (PARITY | TIMEOUT) != 0 || (!aux && matches!(byte, 0 | 0xff)) {
            if aux {
                self.mouse = mouse::Decoder::new();
                self.report(Error::MouseData);
            } else {
                self.keyboard.discard_damaged_sequence();
                self.report(Error::KeyboardData);
            }
            return false;
        }
        let event = if aux {
            self.mouse.decode(byte).map(Event::Pointer)
        } else {
            self.keyboard.decode(byte).map(Event::Key)
        };
        if let Some(event) = event {
            if matches!(event, Event::Key(key) if key.pressed && key.control && !key.extended && key.scan_code == 0x2e)
            {
                return true;
            }
            if self.len == CAPACITY {
                self.report(if aux {
                    Error::MouseOverflow
                } else {
                    Error::KeyboardOverflow
                });
            } else {
                self.events[(self.head + self.len) % CAPACITY] = Some(event);
                self.len += 1;
            }
        }
        false
    }

    fn pop(&mut self) -> Result<Option<Event>, Error> {
        if self.errors != 0 {
            let index = self.errors.trailing_zeros() as usize;
            self.errors &= !(1 << index);
            return Err(ERRORS[index]);
        }
        if self.len == 0 {
            return Ok(None);
        }
        let event = self.events[self.head].take();
        self.head = (self.head + 1) % CAPACITY;
        self.len -= 1;
        Ok(event)
    }
}

static mut INPUT: Input = Input::new();
static KEYBOARD_PRESENT: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);
static MOUSE_PRESENT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn wait_event() -> Result<Option<Event>, Error> {
    // SAFETY: CLI excludes both interrupt gates on the single boot CPU. The
    // borrow ends before enabling IRQs. STI delays delivery through HLT.
    unsafe {
        asm!("cli", options(nostack));
        let result = (*ptr::addr_of_mut!(INPUT)).pop();
        if matches!(result, Ok(None)) {
            asm!("sti; hlt", options(nostack));
        } else {
            asm!("sti", options(nostack));
        }
        result
    }
}

/// Poll the foreground event queue without sleeping, for the user input ABI.
#[allow(dead_code)] // Referenced from the assembly-backed syscall entry.
pub fn poll_event() -> Result<Option<Event>, Error> {
    if !KEYBOARD_PRESENT.load(core::sync::atomic::Ordering::Relaxed)
        && !MOUSE_PRESENT.load(core::sync::atomic::Ordering::Relaxed)
    {
        return Err(Error::NoDevice);
    }
    unsafe {
        #[cfg(target_arch = "x86_64")]
        let flags: u64;
        #[cfg(target_arch = "x86")]
        let flags: u32;
        #[cfg(target_arch = "x86_64")]
        asm!("pushfq", "pop {}", "cli", out(reg) flags);
        #[cfg(target_arch = "x86")]
        asm!("pushfd", "pop {}", "cli", out(reg) flags);
        let result = (*ptr::addr_of_mut!(INPUT)).pop();
        if flags & (1 << 9) != 0 {
            asm!("sti", options(nostack));
        }
        result
    }
}

/// Whether a console read can return a key or an input error without waiting.
#[cfg(target_arch = "x86_64")]
pub fn console_ready() -> bool {
    if !KEYBOARD_PRESENT.load(core::sync::atomic::Ordering::Relaxed) { return false; }
    unsafe {
        #[cfg(target_arch = "x86_64")]
        let flags: u64;
        #[cfg(target_arch = "x86")]
        let flags: u32;
        #[cfg(target_arch = "x86_64")]
        asm!("pushfq", "pop {}", "cli", out(reg) flags);
        #[cfg(target_arch = "x86")]
        asm!("pushfd", "pop {}", "cli", out(reg) flags);
        let input = &*ptr::addr_of!(INPUT);
        let ready = input.errors != 0 || (0..input.len).any(|i| {
            matches!(input.events[(input.head + i) % CAPACITY], Some(Event::Key(key))
                if key.pressed && (matches!(key.scan_code, 0x1c | 0x0e) || key.character.is_some()))
        });
        if flags & (1 << 9) != 0 { asm!("sti", options(nostack)); }
        ready
    }
}

fn status() -> u8 {
    // SAFETY: the driver owns these controller ports.
    unsafe { inb(STATUS) }
}

fn data() -> u8 {
    // SAFETY: callers have observed OUTPUT_FULL.
    unsafe { inb(DATA) }
}

fn write(port: u16, byte: u8) -> bool {
    for _ in 0..WAIT_LIMIT {
        let s = status();
        if s == 0xff {
            break;
        }
        if s & INPUT_FULL == 0 {
            // SAFETY: the controller is ready to accept a command or data.
            unsafe { outb(port, byte) };
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

fn reply(aux: bool) -> Option<u8> {
    for _ in 0..WAIT_LIMIT {
        let s = status();
        if s == 0xff {
            break;
        }
        if s & OUTPUT_FULL != 0 {
            let byte = data();
            if (s & AUX != 0) == aux {
                return (s & (TIMEOUT | PARITY) == 0).then_some(byte);
            }
            // The other device may already be reporting during setup.
            // SAFETY: initialization runs with IF clear.
            let _ = unsafe { (*ptr::addr_of_mut!(INPUT)).receive(s, byte) };
        }
        core::hint::spin_loop();
    }
    None
}

fn configure(config: u8) -> bool {
    write(STATUS, 0x60) && write(DATA, config)
}

fn device_command(aux: bool, byte: u8) -> bool {
    // 0xd4 routes the next data write to the mouse. Retry only on RESEND.
    for _ in 0..3 {
        if (aux && !write(STATUS, 0xd4)) || !write(DATA, byte) {
            return false;
        }
        match reply(aux) {
            Some(0xfa) => return true,
            Some(0xfe) => continue,
            _ => break,
        }
    }
    false
}

pub struct Devices {
    pub keyboard: bool,
    pub mouse: bool,
}

pub fn initialize() -> Devices {
    let absent = Devices {
        keyboard: false,
        mouse: false,
    };
    // Disable both clocks before flushing stale firmware input.
    if !write(STATUS, 0xad) || !write(STATUS, 0xa7) {
        return absent;
    }
    for _ in 0..WAIT_LIMIT {
        if status() & OUTPUT_FULL == 0 {
            break;
        }
        data();
    }
    if status() & OUTPUT_FULL != 0 || !write(STATUS, 0x20) {
        return absent;
    }
    let Some(config) = reply(false) else {
        return absent;
    };
    let mut config = (config | TRANSLATE | DISABLE_KEYBOARD | DISABLE_MOUSE)
        & !(KEYBOARD_IRQ_ENABLE | MOUSE_IRQ_ENABLE);
    if !configure(config) {
        return absent;
    }

    // Test controller interfaces before either device can stream bytes.
    let first = write(STATUS, 0xab) && reply(false) == Some(0);
    let second = write(STATUS, 0xa9) && reply(false) == Some(0);
    // Reset the mouse to its standard three-byte protocol (BAT and device ID).
    let mouse = second
        && write(STATUS, 0xa8)
        && device_command(true, 0xff)
        && reply(true) == Some(0xaa)
        && reply(true) == Some(0)
        && device_command(true, 0xf4);
    let keyboard = first && write(STATUS, 0xae) && device_command(false, 0xf4);
    if keyboard {
        config = (config & !DISABLE_KEYBOARD) | KEYBOARD_IRQ_ENABLE;
    }
    if mouse {
        config = (config & !DISABLE_MOUSE) | MOUSE_IRQ_ENABLE;
    }
    if !configure(config) {
        return absent;
    }

    // Pick up input that arrived before the controller IRQ enables.
    capture(status());
    if keyboard {
        interrupt_controller::unmask(1);
    }
    if mouse {
        interrupt_controller::unmask(12);
    }
    KEYBOARD_PRESENT.store(keyboard, core::sync::atomic::Ordering::Relaxed);
    MOUSE_PRESENT.store(mouse, core::sync::atomic::Ordering::Relaxed);
    Devices { keyboard, mouse }
}

fn capture(s: u8) -> bool {
    // SAFETY: called only with IF clear at initialization or in an IRQ gate.
    let input = unsafe { &mut *ptr::addr_of_mut!(INPUT) };
    if s == 0xff {
        input.report(Error::ControllerLost);
        false
    } else if s & OUTPUT_FULL != 0 {
        input.receive(s, data())
    } else {
        false
    }
}

#[unsafe(no_mangle)]
extern "C" fn keyboard_irq() {
    #[cfg(target_arch = "x86_64")]
    crate::trace::interrupt(1);
    let _cancel = capture(status());
    interrupt_controller::eoi(1);
    #[cfg(target_arch = "x86_64")]
    if _cancel {
        crate::process::cancel_from_keyboard();
    }
}

#[unsafe(no_mangle)]
extern "C" fn mouse_irq() {
    #[cfg(target_arch = "x86_64")]
    crate::trace::interrupt(2);
    capture(status());
    interrupt_controller::eoi(12);
}

#[cfg(feature = "test-input")]
pub fn inject_test_samples() {
    // QEMU's i8042 does not expose timeout/parity bits via qtest. Inject
    // samples immediately after port I/O, before the foreground enables IF.
    capture(0xff);
    let input = unsafe { &mut *ptr::addr_of_mut!(INPUT) };
    assert!(matches!(input.pop(), Err(Error::ControllerLost)));
    input.receive(OUTPUT_FULL, 0xe0);
    input.receive(OUTPUT_FULL | PARITY, 0x2d);
    assert!(matches!(input.pop(), Err(Error::KeyboardData)));
    assert!(matches!(input.pop(), Ok(None)));

    input.receive(OUTPUT_FULL, 0xe1);
    input.receive(OUTPUT_FULL | TIMEOUT, 0x15);
    // Fill the FIFO with 'a' through 'o', then drop 'x' and a mouse packet.
    for code in [
        0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18,
        0x2d,
    ] {
        input.receive(OUTPUT_FULL, code);
    }
    for byte in [0x08, 1, 1] {
        input.receive(OUTPUT_FULL | AUX, byte);
    }
}
