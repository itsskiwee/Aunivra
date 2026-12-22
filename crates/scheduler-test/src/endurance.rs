#![no_std]
#![no_main]
mod stress_work;
use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    // The host sends F12 after the requested wall-clock duration.
    sdk::write(b"ENDURANCE_START\n");
    loop {
        stress_work::cycle();
        sdk::write(b"ENDURANCE_CYCLE\n");
        if stop_requested() { break; }
    }
    stress_work::benchmark();
    sdk::write(b"ENDURANCE_PASS\n");
    sdk::exit(0)
}

fn stop_requested() -> bool {
    loop {
        match sdk::poll_input() {
            Ok(Some(event)) if event.kind == sdk::INPUT_EVENT_KEY
                && event.flags & sdk::INPUT_KEY_PRESSED != 0
                && event.code == 0x58 => return true,
            Ok(Some(_)) => continue,
            Ok(None) => return false,
            Err(_) => {
                sdk::write(b"STRESS_FAIL_INPUT\n");
                sdk::exit(1);
            }
        }
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! { sdk::write(b"STRESS_PANIC\n"); sdk::exit(1) }
