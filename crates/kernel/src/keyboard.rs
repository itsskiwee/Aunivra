//! Translated Set 1 keyboard events.

#[derive(Clone, Copy)]
pub struct KeyEvent {
    pub scan_code: u8,
    pub extended: bool,
    pub pressed: bool,
    #[allow(dead_code)] // Exposed by the assembly-backed user input syscall.
    pub shift: bool,
    pub control: bool,
    #[allow(dead_code)] // Exposed by the assembly-backed user input syscall.
    pub alt: bool,
    pub character: Option<u8>,
}

pub struct Decoder {
    extended: bool,
    pause_bytes: u8,
    left_shift: bool,
    right_shift: bool,
    left_control: bool,
    right_control: bool,
    left_alt: bool,
    right_alt: bool,
    caps_lock: bool,
    caps_down: bool,
}

impl Decoder {
    pub const fn new() -> Self {
        Self {
            extended: false,
            pause_bytes: 0,
            left_shift: false,
            right_shift: false,
            left_control: false,
            right_control: false,
            left_alt: false,
            right_alt: false,
            caps_lock: false,
            caps_down: false,
        }
    }

    pub fn discard_damaged_sequence(&mut self) {
        // A lost break byte can otherwise leave a modifier stuck.
        *self = Self {
            caps_lock: self.caps_lock,
            ..Self::new()
        };
    }

    pub fn decode(&mut self, byte: u8) -> Option<KeyEvent> {
        // Pause has no break code. On a truncated sequence, reprocess the
        // first mismatching byte so a subsequent ordinary key survives.
        const PAUSE_TAIL: [u8; 5] = [0x1d, 0x45, 0xe1, 0x9d, 0xc5];
        if self.pause_bytes != 0 {
            let expected = PAUSE_TAIL[PAUSE_TAIL.len() - self.pause_bytes as usize];
            if byte == expected {
                self.pause_bytes -= 1;
                return None;
            }
            self.pause_bytes = 0;
        }
        if byte == 0xe1 {
            self.pause_bytes = 5;
            self.extended = false;
            return None;
        }
        if byte == 0xe0 {
            self.extended = true;
            return None;
        }

        let extended = core::mem::replace(&mut self.extended, false);

        let released = byte & 0x80 != 0;
        let code = byte & 0x7f;
        // Print Screen's extended fake Shift bytes do not change modifiers.
        match (extended, code) {
            (false, 0x2a) => self.left_shift = !released,
            (false, 0x36) => self.right_shift = !released,
            (false, 0x3a) if released => self.caps_down = false,
            (false, 0x3a) if !self.caps_down => {
                self.caps_lock = !self.caps_lock;
                self.caps_down = true;
            }
            (false, 0x1d) => self.left_control = !released,
            (true, 0x1d) => self.right_control = !released,
            (false, 0x38) => self.left_alt = !released,
            (true, 0x38) => self.right_alt = !released,
            _ => {}
        }
        Some(KeyEvent {
            scan_code: code,
            extended,
            pressed: !released,
            shift: self.left_shift || self.right_shift,
            control: self.left_control || self.right_control,
            alt: self.left_alt || self.right_alt,
            character: (!released && !extended)
                .then(|| ascii_character(code, self.left_shift || self.right_shift, self.caps_lock))
                .flatten(),
        })
    }
}

// The 8042 translation bit selects the conventional Set 1 byte stream. The
// table below follows the US layout documented by OSDev's PS/2 Keyboard page.
// https://wiki.osdev.org/PS/2_Keyboard
fn ascii_character(code: u8, shift: bool, caps_lock: bool) -> Option<u8> {
    let unshifted = match code {
        0x02..=0x0b => *b"1234567890".get((code - 0x02) as usize)?,
        0x10..=0x19 => *b"qwertyuiop".get((code - 0x10) as usize)?,
        0x1e..=0x26 => *b"asdfghjkl".get((code - 0x1e) as usize)?,
        0x2c..=0x32 => *b"zxcvbnm".get((code - 0x2c) as usize)?,
        0x39 => b' ',
        0x0c => b'-',
        0x0d => b'=',
        0x1a => b'[',
        0x1b => b']',
        0x27 => b';',
        0x28 => b'\'',
        0x29 => b'`',
        0x2b => b'\\',
        0x33 => b',',
        0x34 => b'.',
        0x35 => b'/',
        _ => return None,
    };
    if unshifted.is_ascii_alphabetic() {
        return Some(if shift ^ caps_lock {
            unshifted.to_ascii_uppercase()
        } else {
            unshifted
        });
    }
    if !shift {
        return Some(unshifted);
    }
    Some(match code {
        0x02..=0x0b => *b"!@#$%^&*()".get((code - 0x02) as usize)?,
        0x0c => b'_',
        0x0d => b'+',
        0x1a => b'{',
        0x1b => b'}',
        0x27 => b':',
        0x28 => b'"',
        0x29 => b'~',
        0x2b => b'|',
        0x33 => b'<',
        0x34 => b'>',
        0x35 => b'?',
        _ => unshifted,
    })
}
