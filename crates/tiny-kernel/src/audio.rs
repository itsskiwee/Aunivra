use core::arch::asm;

use crate::{Console, timer};

/// Play a short 880 Hz tone using PIT channel 2 and the legacy PC speaker.
/// This is compiled only in the optional `audio-pc-speaker` profile.
pub fn beep(console: &mut Console) {
    unsafe {
        let divisor = (1_193_182u32 / 880) as u16;
        crate::outb(0x43, 0xb6);
        crate::outb(0x42, divisor as u8);
        crate::outb(0x42, (divisor >> 8) as u8);
        let speaker = crate::inb(0x61);
        crate::outb(0x61, speaker | 0x03);
    }

    let started = timer::ticks();
    while timer::ticks().wrapping_sub(started) < 12 {
        unsafe { asm!("hlt", options(nomem, nostack)) };
    }

    unsafe {
        crate::outb(0x61, crate::inb(0x61) & !0x03);
    }
    console.write(b"beep\n");
}
