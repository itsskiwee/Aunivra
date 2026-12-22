use aunivra_user_sdk as sdk;

/// Exercise copy-in, copy-out, overflow and unknown syscall validation.
pub fn run() -> bool {
    let Some(page) = sdk::map(8192, true) else {
        return false;
    };
    if !sdk::unmap(unsafe { page.add(4096) }, 4096) {
        return false;
    }
    let mut seed = 0x781a_43d9_027b_5e11u64;
    for _ in 0..1024 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let address = match seed % 5 {
            0 => 0,
            1 => 0xffff_8000_0000_0000 | (seed & 0xffff),
            2 => 0x0000_8000_0000_0000 | (seed & 0xffff),
            3 => u64::MAX - (seed & 3),
            _ => page as u64 + 4093,
        };
        let results = unsafe {
            [
                sdk::syscall(1, address, 8, 0, 0).0,
                sdk::syscall(41, address, 8, sdk::READ, 0).0,
                sdk::syscall(22, address, 0, 0, 0).0,
                sdk::syscall(0x1000 | (seed & 0xffff), 0, 0, 0, 0).0,
            ]
        };
        if results.iter().any(|&result| result != sdk::ERROR) {
            return false;
        }
    }
    sdk::unmap(page, 4096)
}
