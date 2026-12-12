//! Read-only application smoke test for emulator and physical bring-up.
#![no_std]
#![no_main]

use aunivra_tiny_abi::{
    PAGE, entry, error,
    user::{self, Args},
};
use core::{ptr, slice};

entry!(main);

static mut INITIAL: u32 = 0x1234_5678;
static mut ZERO: [u8; 1024] = [0; 1024];

fn check() -> bool {
    unsafe {
        // Volatile checks prevent the compiler from folding a loader test.
        if ptr::read_volatile(&raw const INITIAL) != 0x1234_5678
            || ptr::read_volatile(&raw const ZERO[1023]) != 0
        {
            return false;
        }
        ptr::write_volatile(&raw mut INITIAL, 0);
        ptr::write_volatile(&raw mut ZERO[1023], 1);
        let Ok(base) = user::pages(7) else {
            return false;
        };
        let memory = slice::from_raw_parts_mut(base, 7 * PAGE);
        if memory.iter().any(|&b| b != 0) || user::pages(8) != Err(error::FULL) {
            return false;
        }
        for (i, b) in memory.iter_mut().enumerate() {
            *b = (i as u8).wrapping_add(1);
        }
        if user::pages(1) != Ok(base) || user::pages(7) != Ok(base) {
            return false;
        }
        let memory = slice::from_raw_parts_mut(base, 7 * PAGE);
        if memory[..PAGE]
            .iter()
            .enumerate()
            .any(|(i, &b)| b != (i as u8).wrapping_add(1))
            || memory[PAGE..].iter().any(|&b| b != 0)
        {
            return false;
        }
        if user::pages(0) != Ok(base) {
            return false;
        }
    }
    let mut buf = [0; 32 * 33 + 6]; // all boot names, newlines and data/
    let Ok(n) = user::list(b"/", &mut buf) else {
        return false;
    };
    if !buf[..n].split(|&b| b == b'\n').any(|b| b == b"readme.txt") {
        return false;
    }
    let Ok(n) = user::read(b"readme.txt", &mut buf) else {
        return false;
    };
    if !buf[..n].starts_with(b"Aunivra") {
        return false;
    }
    let tick = user::ticks();
    user::sleep(2).is_ok() && user::ticks().wrapping_sub(tick) >= 2
}

fn main(_: Args) -> u8 {
    if check() {
        let _ = user::write(b"PASS memory, files and timer\n");
        0
    } else {
        let _ = user::write(b"FAIL application check\n");
        1
    }
}
