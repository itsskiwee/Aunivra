//! PIT channel 0 timer using the legacy 8259A IRQ0 path.

use aunivra_x86_io::outb;

// IBM PC PIT input clock is approximately 1.193182 MHz; channel 0 mode 3
// generates a periodic square wave (8254 datasheet, mode-control word).
const PIT_CHANNEL0: u16 = 0x40;
const PIT_COMMAND: u16 = 0x43;
const PIT_INPUT_HZ: u32 = 1_193_182;
pub const TICKS_PER_SECOND: u64 = 100;
const PIT_DIVISOR: u16 = (PIT_INPUT_HZ / TICKS_PER_SECOND as u32) as u16;
const PIT_CHANNEL0_RATE_GENERATOR: u8 = 0x36;

static mut TICKS: u64 = 0;

pub fn ticks() -> u64 {
    #[cfg(target_arch = "x86_64")]
    if let Some(ns) = crate::hpet::now_ns() {
        return ns / (1_000_000_000 / TICKS_PER_SECOND);
    }
    // SAFETY: callers run on the boot CPU; disabling interrupts excludes the
    // timer handler while it updates the counter. Restore the caller's IF
    // state so this remains safe inside handlers and during setup.
    unsafe {
        #[cfg(target_arch = "x86_64")]
        let interrupt_flag: u64;
        #[cfg(target_arch = "x86")]
        let interrupt_flag: u32;
        #[cfg(target_arch = "x86_64")]
        core::arch::asm!("pushfq", "pop {}", out(reg) interrupt_flag, options(preserves_flags));
        #[cfg(target_arch = "x86")]
        core::arch::asm!("pushfd", "pop {}", out(reg) interrupt_flag, options(preserves_flags));
        core::arch::asm!("cli", options(nostack));
        let ticks = TICKS;
        if interrupt_flag & (1 << 9) != 0 {
            core::arch::asm!("sti", options(nostack));
        }
        ticks
    }
}

/// Nanoseconds on a monotonic clock. Falls back to the periodic PIT clock.
#[cfg(target_arch = "x86_64")]
pub fn monotonic_ns() -> u64 {
    crate::hpet::now_ns().unwrap_or_else(|| ticks().saturating_mul(1_000_000_000 / TICKS_PER_SECOND))
}

#[cfg(target_arch = "x86_64")]
pub fn resolution_ns() -> u64 {
    crate::hpet::resolution_ns().unwrap_or(1_000_000_000 / TICKS_PER_SECOND)
}

pub fn initialize() {
    // SAFETY: kernel owns the PIT and PIC; IF is clear during initialization.
    unsafe {
        outb(PIT_COMMAND, PIT_CHANNEL0_RATE_GENERATOR);
        outb(PIT_CHANNEL0, PIT_DIVISOR as u8);
        outb(PIT_CHANNEL0, (PIT_DIVISOR >> 8) as u8);
    }
    super::interrupt_controller::unmask(0);
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn timer_irq() {
    #[cfg(target_arch = "x86_64")]
    crate::trace::interrupt(0);
    // SAFETY: IRQ gates clear IF and the boot CPU is the sole tick writer.
    unsafe {
        TICKS = TICKS.wrapping_add(1);
    }
    #[cfg(target_arch = "x86_64")]
    crate::hpet::sample();
    crate::idt::report_nmis();
    super::interrupt_controller::eoi(0);
}
