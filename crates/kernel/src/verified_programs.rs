//! The signed kernel contains the complete allowlist for boot-volume programs.
use aunivra_boot_protocol::sha256_from_hex;
use sha2::{Digest, Sha256};

#[cfg(any(feature = "diagnostic-addresses", feature = "test-panic", feature = "test-exception",
    feature = "test-exception-error", feature = "test-double-fault", feature = "test-unexpected-irq",
    feature = "test-input", feature = "test-graphics", feature = "test-allocator",
    feature = "test-machine-check", feature = "test-net-loss", feature = "test-kernel-stack"))]
compile_error!("verified-boot cannot be combined with diagnostic or test features");

const ALLOWED: [[u8; 32]; 3] = [
    sha256_from_hex(env!("AUNIVRA_INIT_SHA256").as_bytes()),
    sha256_from_hex(env!("AUNIVRA_SHELL_SHA256").as_bytes()),
    sha256_from_hex(env!("AUNIVRA_NET_SHA256").as_bytes()),
];

pub fn allowed(image: &[u8]) -> bool {
    let digest = Sha256::digest(image);
    ALLOWED.iter().any(|expected| digest[..] == expected[..])
}

pub fn init_allowed(image: &[u8]) -> bool {
    Sha256::digest(image)[..] == ALLOWED[0]
}
