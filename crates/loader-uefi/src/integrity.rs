//! SHA-256 binding for the kernel file embedded in the signed loader.
use sha2::{Digest, Sha256};
use aunivra_boot_protocol::sha256_from_hex;

// A missing or malformed digest is a build error in the verified profile.
const KERNEL_DIGEST: [u8; 32] = sha256_from_hex(env!("AUNIVRA_KERNEL_SHA256").as_bytes());

fn matches_digest(kernel: &[u8], expected: &[u8; 32]) -> bool {
    Sha256::digest(kernel)[..] == *expected
}

pub fn kernel_matches(kernel: &[u8]) -> bool {
    matches_digest(kernel, &KERNEL_DIGEST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vector_and_tampering() {
        let expected = sha256_from_hex(b"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(matches_digest(b"abc", &expected));
        assert!(!matches_digest(b"abd", &expected));
    }

    #[test]
    #[should_panic]
    fn rejects_invalid_digest() {
        sha256_from_hex(b"bad");
    }
}
