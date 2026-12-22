//! Construction of the initial userspace stack for ABI v1.
use crate::{process_context::Frame, process_vm::AddressSpace};

pub const EMPTY: &[u8] = &[0, 0, 0, 0];
pub const MAX_BYTES: usize = 4096;
const MAX_ARGS: usize = 16;
const MAX_ENV: usize = 16;

/// The wire format contains two little-endian u16 counts followed by
/// NUL-terminated argument strings and environment strings.
pub fn frame(space: &mut AddressSpace, entry: usize, top: usize, blob: &[u8]) -> Result<Frame, ()> {
    if blob.len() < 4 || blob.len() > MAX_BYTES {
        return Err(());
    }
    let argc = u16::from_le_bytes([blob[0], blob[1]]) as usize;
    let envc = u16::from_le_bytes([blob[2], blob[3]]) as usize;
    if argc > MAX_ARGS || envc > MAX_ENV {
        return Err(());
    }
    let count = argc + envc;
    let mut ranges = [(0usize, 0usize); MAX_ARGS + MAX_ENV];
    let mut offset = 4;
    for range in &mut ranges[..count] {
        let end = offset + blob[offset..].iter().position(|&b| b == 0).ok_or(())? + 1;
        *range = (offset, end);
        offset = end;
    }
    if offset != blob.len() {
        return Err(());
    }
    let mut cursor = top;
    let mut pointers = [0u64; MAX_ARGS + MAX_ENV];
    for i in (0..count).rev() {
        let (start, end) = ranges[i];
        cursor = cursor.checked_sub(end - start).ok_or(())?;
        space.write(cursor, &blob[start..end])?;
        pointers[i] = cursor as u64;
    }
    // A fake return address keeps the C entry stack aligned to 8 mod 16.
    let words = 1 + 1 + argc + 1 + envc + 1;
    let stack = (cursor.checked_sub(words * 8 + 8).ok_or(())? & !15) + 8;
    let mut data = [0u8; (2 + MAX_ARGS + 1 + MAX_ENV + 1) * 8];
    let mut at = 8;
    data[at..at + 8].copy_from_slice(&(argc as u64).to_le_bytes());
    at += 8;
    for i in 0..argc {
        data[at..at + 8].copy_from_slice(&pointers[i].to_le_bytes());
        at += 8;
    }
    at += 8;
    for i in argc..count {
        data[at..at + 8].copy_from_slice(&pointers[i].to_le_bytes());
        at += 8;
    }
    at += 8;
    space.write(stack, &data[..at])?;
    let mut frame = Frame::user(entry, stack, argc);
    frame.rsi = (stack + 16) as u64;
    frame.rdx = (stack + 16 + (argc + 1) * 8) as u64;
    Ok(frame)
}
