#![no_std]
#![no_main]

use aunivra_tiny_abi::{
    entry,
    user::{self, Args},
};

entry!(main);

fn main(args: Args) -> u8 {
    let _ = user::write(b"Hello");
    let mut i = 1;
    while let Some(arg) = args.get(i) {
        let _ = user::write(b" ");
        let _ = user::write(arg);
        i += 1;
    }
    let _ = user::write(b"!\n");
    0
}
