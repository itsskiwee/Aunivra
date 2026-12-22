//! Host-side tests run the kernel's parsers with hardware access stubbed out.
#![allow(dead_code, unexpected_cfgs)]
extern crate alloc;

mod sync {
    pub type Guard<'a, T> = std::sync::MutexGuard<'a, T>;
    pub struct SpinLock<T>(std::sync::Mutex<T>);
    impl<T> SpinLock<T> {
        pub const fn new(value: T) -> Self { Self(std::sync::Mutex::new(value)) }
        pub fn lock(&self) -> Guard<'_, T> { self.0.lock().unwrap() }
    }
}
mod rtc { pub fn unix_ns() -> Option<u64> { Some(1) } }
mod timer { pub fn monotonic_ns() -> u64 { 0 } }
mod virtio_net {
    pub const MAX_FRAME: usize = 1536;
    pub fn mac() -> Option<[u8; 6]> { None }
    pub fn receive(_: &mut [u8]) -> Option<usize> { None }
    pub fn transmit(_: &[u8]) -> Option<()> { None }
}
fn serial_line(_: &str) {}

#[path = "../../../crates/kernel/src/user_process.rs"]
mod user_process;
#[path = "../../../crates/kernel/src/vfs.rs"]
mod vfs;
#[path = "../../../crates/kernel/src/net.rs"]
mod net;
#[path = "../../../crates/kernel/src/page_allocator.rs"]
mod page_allocator;
static PAGE_ALLOCATOR: sync::SpinLock<page_allocator::PageAllocator> =
    sync::SpinLock::new(page_allocator::PageAllocator::new());

#[cfg(test)]
mod tests {
    use super::user_process::parse_elf;

    fn image() -> [u8; 128] {
        let mut b = [0u8; 128];
        b[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        b[16..18].copy_from_slice(&2u16.to_le_bytes());
        b[18..20].copy_from_slice(&62u16.to_le_bytes());
        b[20..24].copy_from_slice(&1u32.to_le_bytes());
        b[24..32].copy_from_slice(&0x400000u64.to_le_bytes());
        b[32..40].copy_from_slice(&64u64.to_le_bytes());
        b[52..54].copy_from_slice(&64u16.to_le_bytes());
        b[54..56].copy_from_slice(&56u16.to_le_bytes());
        b[56..58].copy_from_slice(&1u16.to_le_bytes());
        b[64..68].copy_from_slice(&1u32.to_le_bytes());
        b[68..72].copy_from_slice(&5u32.to_le_bytes());
        b[72..80].copy_from_slice(&120u64.to_le_bytes());
        b[80..88].copy_from_slice(&0x400000u64.to_le_bytes());
        b[96..104].copy_from_slice(&8u64.to_le_bytes());
        b[104..112].copy_from_slice(&4096u64.to_le_bytes());
        b
    }

    #[test]
    fn elf_rejects_writable_code_and_dynamic_images() {
        let mut b = image();
        assert!(parse_elf(&b).is_some());
        b[68] = 7;
        assert!(parse_elf(&b).is_none());
        for kind in [2u32, 3, 7] {
            b = image();
            b[64..68].copy_from_slice(&kind.to_le_bytes());
            assert!(parse_elf(&b).is_none());
        }
    }

    #[test]
    fn elf_mutation_fuzz() {
        let mut seed = 0x8152_07aa_4681_19fbu64;
        for i in 0..25_000 {
            let mut b = image();
            for _ in 0..1 + i % 5 {
                seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
                let at = seed as usize % b.len();
                b[at] ^= (seed >> 32) as u8 | 1;
            }
            let length = if i % 3 == 0 { seed as usize % 129 } else { 128 };
            if let Some((entry, segments, count)) = parse_elf(&b[..length]) {
                assert!(count > 0 && count <= segments.len());
                assert!(segments[..count].iter().any(|s| s.flags & 1 != 0 && entry >= s.address && entry < s.address + s.memory_size));
                for s in &segments[..count] {
                    assert_ne!(s.flags & 3, 3);
                    assert!(s.offset + s.file_size <= length as u64);
                }
            }
        }
    }
}
