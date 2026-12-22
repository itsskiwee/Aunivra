#![no_std]
#![no_main]
use aunivra_user_sdk as sdk;
use core::{panic::PanicInfo, ptr};

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    // A user read of the kernel image must fault.
    unsafe {
        ptr::read_volatile(0xffff_ffff_8000_0000 as *const u8);
    }
    sdk::exit(1)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    sdk::exit(2)
}
