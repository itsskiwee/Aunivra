//! Validation of static x86-64 userspace ELF images and CPU NX support.
use core::arch::asm;

const PAGE: u64 = 4096;
const MAX_SEGMENTS: usize = 8;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

#[derive(Clone, Copy, Default)]
pub(crate) struct ElfSegment {
    pub(crate) offset: u64,
    pub(crate) address: u64,
    pub(crate) file_size: u64,
    pub(crate) memory_size: u64,
    pub(crate) flags: u32,
}

pub(crate) fn parse_elf(image: &[u8]) -> Option<(u64, [ElfSegment; MAX_SEGMENTS], usize)> {
    if image.len() < 64 || &image[..4] != b"\x7fELF" || image[4..7] != [2, 1, 1] {
        return None;
    }
    if read_u16(image, 16)? != 2 || read_u16(image, 18)? != 62 || read_u32(image, 20)? != 1 {
        return None;
    }
    let entry = read_u64(image, 24)?;
    let phoff = usize::try_from(read_u64(image, 32)?).ok()?;
    if read_u16(image, 52)? != 64 || read_u16(image, 54)? != 56 {
        return None;
    }
    let count = read_u16(image, 56)? as usize;
    if phoff < 64 || count == 0 || count > 64 || phoff.checked_add(count.checked_mul(56)?)? > image.len() {
        return None;
    }
    let mut segments = [ElfSegment {
        offset: 0,
        address: 0,
        file_size: 0,
        memory_size: 0,
        flags: 0,
    }; MAX_SEGMENTS];
    let mut found = 0;
    let mut entry_ok = false;
    for index in 0..count {
        let at = phoff + index * 56;
        let kind = read_u32(image, at)?;
        // This loader supports static executables without interpreters or TLS.
        if matches!(kind, 2 | 3 | 7) || kind == 0x6474_e551 && read_u32(image, at + 4)? & PF_X != 0 {
            return None;
        }
        if kind != 1 {
            continue;
        }
        if found == MAX_SEGMENTS {
            return None;
        }
        let flags = read_u32(image, at + 4)?;
        let offset = read_u64(image, at + 8)?;
        let address = read_u64(image, at + 16)?;
        let file_size = read_u64(image, at + 32)?;
        let memory_size = read_u64(image, at + 40)?;
        let align = read_u64(image, at + 48)?;
        let end = address.checked_add(memory_size)?;
        if flags & !7 != 0
            || flags & PF_R == 0
            || flags & (PF_W | PF_X) == (PF_W | PF_X)
            || file_size > memory_size
            || memory_size == 0
            || memory_size > 64 * 1024
            || offset.checked_add(file_size)? > image.len() as u64
            || address < 0x10000
            || end > 0x0000_8000_0000_0000
            || (align != 0 && (align != PAGE || address % PAGE != offset % PAGE))
        {
            return None;
        }
        let page_start = address & !(PAGE - 1);
        let page_end = end.checked_add(PAGE - 1)? & !(PAGE - 1);
        for previous in &segments[..found] {
            let previous_end = previous
                .address
                .checked_add(previous.memory_size)?
                .checked_add(PAGE - 1)?
                & !(PAGE - 1);
            if page_start < previous_end && page_end > (previous.address & !(PAGE - 1)) {
                return None;
            }
        }
        if flags & PF_X != 0 && entry >= address && entry < end {
            entry_ok = true;
        }
        segments[found] = ElfSegment {
            offset,
            address,
            file_size,
            memory_size,
            flags,
        };
        found += 1;
    }
    if found == 0 || !entry_ok {
        return None;
    }
    Some((entry, segments, found))
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn read_u64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

pub(crate) fn nx_enabled() -> bool {
    use core::arch::x86_64::__cpuid;
    if __cpuid(0x8000_0000).eax < 0x8000_0001 || __cpuid(0x8000_0001).edx & (1 << 20) == 0 {
        return false;
    }
    let efer: u32;
    unsafe {
        asm!("rdmsr", in("ecx") 0xc000_0080u32, out("eax") efer, out("edx") _, options(nomem, nostack, preserves_flags));
    }
    efer & (1 << 11) != 0
}
