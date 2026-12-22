//! Network device fallback for kernels built without the VirtIO driver.
use crate::page_allocator::PageAllocator;

pub const MAX_FRAME: usize = 1514;
pub fn initialize(_: u64, _: &mut PageAllocator) {}
pub fn owned_bytes() -> u64 {
    0
}
pub fn mac() -> Option<[u8; 6]> {
    None
}
pub fn receive(_: &mut [u8; MAX_FRAME]) -> Option<usize> {
    None
}
pub fn transmit(_: &[u8]) -> Option<()> {
    None
}
