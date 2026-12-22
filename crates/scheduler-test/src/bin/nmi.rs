#![no_std]
#![no_main]

use aunivra_user_sdk as sdk;
use core::{arch::asm, panic::PanicInfo};

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    sdk::write(b"NMI_TEST_WAIT\n");
    let deadline = sdk::monotonic_ns().saturating_add(3_000_000_000);
    while sdk::monotonic_ns() < deadline {
        let result: u64;
        // Keep caller-saved registers live while the host injects an NMI.
        unsafe {
            asm!("mov r8, 0x12345678", "mov r9, r8", "mov r10, r8",
                 "mov ecx, 2000000", "2:", "pause", "dec ecx", "jnz 2b",
                 "xor r8, r9", "xor r8, r10", "mov {result}, r8",
                 result = out(reg) result, out("rcx") _, out("r8") _, out("r9") _, out("r10") _,
                 options(nostack));
        }
        if result != 0x12345678 { sdk::exit(1); }
    }
    sdk::write(b"NMI_TEST_PASS\n");
    sdk::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! { sdk::exit(1) }
