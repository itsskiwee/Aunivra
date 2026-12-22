#![no_std]
#![no_main]

use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

fn check(ok: bool) {
    if !ok {
        sdk::write(b"LOW_MEMORY_FAIL\n");
        sdk::exit(1);
    }
}

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    for _ in 0..3 {
        let before = sdk::memory_pressure_statistics().unwrap();
        let child = sdk::spawn(b"/AUNIVRA/PRESS.ELF");
        check(child != sdk::ERROR && sdk::wait(child) == sdk::ERROR);
        let after = sdk::memory_pressure_statistics().unwrap();
        check(after.denied_user_pages > before.denied_user_pages
            && after.free_bytes > after.reserve_bytes);
    }
    sdk::write(b"LOW_MEMORY_PASS\n");
    sdk::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    sdk::write(b"LOW_MEMORY_FAIL\n");
    sdk::exit(1)
}
