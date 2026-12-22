#![no_std]
#![no_main]
use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

unsafe fn equal(pointer: *const u8, bytes: &[u8]) -> bool {
    if pointer.is_null() {
        return false;
    }
    for (i, &byte) in bytes.iter().enumerate() {
        if unsafe { pointer.add(i).read() } != byte {
            return false;
        }
    }
    unsafe { pointer.add(bytes.len()).read() == 0 }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn _start(argc: usize, argv: *const *const u8, envp: *const *const u8) -> ! {
    if argc != 2 || unsafe { !(*argv.add(2)).is_null() || !(*envp.add(1)).is_null() } {
        sdk::exit(1);
    }
    if unsafe {
        equal(*argv, b"before") && equal(*argv.add(1), b"exec") && equal(*envp, b"MODE=start")
    } {
        sdk::exec_with(b"/AUNIVRA/ARGS.ELF", &["after", "exec"], &["MODE=done"]);
        sdk::exit(2);
    }
    if unsafe {
        equal(*argv, b"after") && equal(*argv.add(1), b"exec") && equal(*envp, b"MODE=done")
    } {
        sdk::exit(37);
    }
    sdk::exit(3)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    sdk::exit(4)
}
