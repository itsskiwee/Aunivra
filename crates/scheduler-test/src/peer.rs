#![no_std]
#![no_main]
use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    let Some(memory) = sdk::map(4096, true) else {
        sdk::exit(1);
    };
    unsafe { memory.cast::<u64>().write_volatile(0xfeed_beef) };
    let mut bytes = [0u8; 64];
    let (length, sender) = sdk::receive(&mut bytes);
    if length != 4
        || &bytes[..4] != b"ping"
        || sender != sdk::parent_id()
        || sdk::send(sender, b"pong") != 0
    {
        sdk::exit(1);
    }
    sdk::exit(42)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    sdk::exit(1)
}
