#![no_std]
#![no_main]

const _: &str = include_str!("../linker.ld");

core::arch::global_asm!(
    ".equ TEST_E820_RECORDS, {records}",
    include_str!("../bios.S"),
    records = const if cfg!(feature = "test-e820-overflow") { 65 } else if cfg!(feature = "test-e820-exact") { 64 } else { 0 },
    options(att_syntax),
);

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
