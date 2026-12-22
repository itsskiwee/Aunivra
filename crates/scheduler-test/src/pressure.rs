#![no_std]
#![no_main]
use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    let Some(memory) = sdk::map(1 << 30, true) else {
        sdk::exit(2);
    };
    // Commit pages until the guest runs out of physical memory.
    for offset in (0..1 << 30).step_by(4096) {
        unsafe { memory.add(offset).write_volatile(0x5a) };
    }
    sdk::exit(3)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    sdk::exit(4)
}
