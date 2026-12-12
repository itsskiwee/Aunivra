#![no_std]
#![no_main]

const _: &str = include_str!("../linker.ld");

core::arch::global_asm!(include_str!("boot.S"), options(att_syntax));

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
