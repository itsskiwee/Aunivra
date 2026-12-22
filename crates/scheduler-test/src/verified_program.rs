#![no_std]
#![no_main]
use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    if sdk::spawn(b"/AUNIVRA/BAD.ELF") != sdk::ERROR { sdk::exit(1); }
    let child = sdk::spawn(b"/AUNIVRA/SHELL.ELF");
    if child == sdk::ERROR || sdk::send(child, b"ping") != 0 { sdk::exit(2); }
    let mut message = [0; 64];
    let (count, sender) = sdk::receive(&mut message);
    if count != 4 || sender != child || &message[..4] != b"pong" || sdk::wait(child) != 42 {
        sdk::exit(3);
    }
    sdk::write(b"VERIFIED_PROGRAMS_PASS\n");
    sdk::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! { sdk::exit(4) }
