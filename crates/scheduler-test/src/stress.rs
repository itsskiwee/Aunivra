#![no_std]
#![no_main]
mod stress_work;
use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    stress_work::cycle();
    stress_work::benchmark();
    sdk::write(b"STRESS_PASS\n");
    sdk::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! { sdk::write(b"STRESS_PANIC\n"); sdk::exit(1) }
