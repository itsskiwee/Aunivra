use core::ptr;

pub const TICKS_PER_SECOND: u32 = 100;

#[unsafe(no_mangle)]
static mut TINY_TICKS: u32 = 0;

pub fn initialize() {
    unsafe {
        // Remap the two 8259 PICs to vectors 32-47 and mask all but IRQ0.
        super::outb(0x20, 0x11);
        super::outb(0xa0, 0x11);
        super::outb(0x21, 0x20);
        super::outb(0xa1, 0x28);
        super::outb(0x21, 0x04);
        super::outb(0xa1, 0x02);
        super::outb(0x21, 0x01);
        super::outb(0xa1, 0x01);
        super::outb(0x21, 0xfe);
        super::outb(0xa1, 0xff);

        // PIT channel 0 at 100 Hz; this supplies uptime and foreground I/O wakeups.
        let divisor: u16 = 11_932;
        super::outb(0x43, 0x36);
        super::outb(0x40, divisor as u8);
        super::outb(0x40, (divisor >> 8) as u8);
    }
}

pub fn ticks() -> u32 {
    unsafe { ptr::read_volatile(ptr::addr_of!(TINY_TICKS)) }
}
