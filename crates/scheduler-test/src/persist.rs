#![no_std]
#![no_main]

use aunivra_user_sdk as sdk;
use core::panic::PanicInfo;

fn check(ok: bool) {
    if !ok {
        sdk::write(b"PERSIST_FAIL\n");
        sdk::exit(1);
    }
}

fn write_version(version: &[u8]) {
    let fd = sdk::open(
        b"/data/state",
        sdk::WRITE | sdk::CREATE | sdk::TRUNCATE,
        0o600,
    );
    check(fd != sdk::ERROR);
    check(sdk::write_fd(fd, version) == version.len() as u64);
    check(sdk::close(fd));
    let times = sdk::file_times(b"/data/state").unwrap_or_else(|| { check(false); sdk::FileTimes::default() });
    check(times.created != 0 && times.modified >= times.created);
    let fd = sdk::open(b"/data/times", sdk::WRITE | sdk::CREATE | sdk::TRUNCATE, 0o600);
    check(fd != sdk::ERROR);
    for time in [times.created, times.modified, times.accessed, times.changed] {
        check(sdk::write_fd(fd, &time.to_le_bytes()) == 8);
    }
    check(sdk::close(fd));
    // Exercise multiple device queue wraps during commit and readback.
    let fd = sdk::open(
        b"/data/padding",
        sdk::WRITE | sdk::CREATE | sdk::TRUNCATE,
        0o600,
    );
    check(fd != sdk::ERROR);
    let block = [0x5a; 1024];
    for _ in 0..16 {
        check(sdk::write_fd(fd, &block) == block.len() as u64);
    }
    check(sdk::close(fd));
    check(sdk::sync());
}

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    let fd = sdk::open(b"/data/state", sdk::READ, 0);
    if fd == sdk::ERROR {
        check(sdk::stat(b"/data").is_some());
        write_version(b"one");
        write_version(b"two");
        sdk::write(b"PERSIST_WRITTEN\n");
    } else {
        let times = sdk::file_times(b"/data/state").unwrap_or_else(|| { check(false); sdk::FileTimes::default() });
        let saved = sdk::open(b"/data/times", sdk::READ, 0);
        check(saved != sdk::ERROR);
        for time in [times.created, times.modified, times.accessed, times.changed] {
            let mut encoded = [0; 8];
            check(sdk::read_fd(saved, &mut encoded) == 8 && u64::from_le_bytes(encoded) == time);
        }
        check(sdk::close(saved));
        let mut bytes = [0; 3];
        check(sdk::read_fd(fd, &mut bytes) == 3);
        check(sdk::close(fd));
        let padding = sdk::open(b"/data/padding", sdk::READ, 0);
        check(padding != sdk::ERROR);
        let mut block = [0; 1024];
        for _ in 0..16 {
            check(sdk::read_fd(padding, &mut block) == block.len() as u64);
            check(block.iter().all(|&byte| byte == 0x5a));
        }
        check(sdk::read_fd(padding, &mut block) == 0 && sdk::close(padding));
        if &bytes == b"two" {
            sdk::write(b"PERSIST_RESTORED\n");
        } else if &bytes == b"one" {
            sdk::write(b"PERSIST_RECOVERED\n");
        } else {
            check(false);
        }
    }
    sdk::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    sdk::write(b"PERSIST_FAIL\n");
    sdk::exit(1)
}
