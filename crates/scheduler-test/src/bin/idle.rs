#![no_std]
#![no_main]

use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    let start = sdk::monotonic_ns();
    sdk::sleep(50);
    if sdk::monotonic_ns().saturating_sub(start) < 490_000_000 {
        sdk::exit(1);
    }
    sdk::write(b"IDLE_INPUT_WAIT\n");
    let mut byte = [0];
    if sdk::read_fd(0, &mut byte) != 1 || byte[0] != b'a' {
        sdk::exit(2);
    }
    sdk::write(b"IDLE_TEST_PASS\n");
    sdk::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    sdk::exit(3)
}
