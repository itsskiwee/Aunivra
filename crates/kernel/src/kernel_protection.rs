//! Seal the kernel image and its boot stack before enabling supervisor writes.
//! The BIOS loader initially maps the image read-only and relies on CR0.WP being
//! clear. Both loaders use 4 KiB leaves for the higher-half image.
use crate::firmware_mapping::Window;
use core::{arch::{asm, x86_64::__cpuid}, sync::atomic::{AtomicU64, Ordering}};

const PAGE: usize = 4096;
const ADDRESS: u64 = 0x000f_ffff_ffff_f000;
const NX: u64 = 1 << 63;
const STACK_TOP: usize = 0xffff_ffff_8000_0000;
const STACK_PAGES: usize = 8;
static READ_ONLY_START: AtomicU64 = AtomicU64::new(0);
static READ_ONLY_END: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" {
    static __text_start: u8;
    static __rodata_start: u8;
    static __data_start: u8;
    static __kernel_end: u8;
}

/// Prevent the writable physical window from creating aliases of sealed pages.
pub fn is_sealed(physical: u64) -> bool {
    let end = READ_ONLY_END.load(Ordering::Acquire);
    let start = READ_ONLY_START.load(Ordering::Relaxed);
    end != 0 && (start..end).contains(&physical)
}

fn read(table: u64, index: usize, window: &mut Window) -> Option<u64> {
    if index >= PAGE / size_of::<u64>() { return None; }
    let page = window.map_ram_page(0, table)?.cast::<u64>();
    // SAFETY: table is a mapped kernel page table and index is within the page.
    Some(unsafe { page.add(index).read_volatile() })
}

fn leaf(root: u64, address: usize, window: &mut Window) -> Option<(u64, usize, u64)> {
    let mut table = root;
    for shift in [39, 30, 21] {
        let entry = read(table, (address >> shift) & 511, window)?;
        if entry & 1 == 0 || entry & 0x80 != 0 {
            return None;
        }
        table = entry & ADDRESS;
    }
    let index = (address >> 12) & 511;
    let entry = read(table, index, window)?;
    (entry & 1 != 0).then_some((table, index, entry))
}

fn update(table: u64, index: usize, value: u64, address: usize, window: &mut Window) -> Option<()> {
    if index >= PAGE / size_of::<u64>() { return None; }
    let page = window.map_ram_page(0, table)?.cast::<u64>();
    // SAFETY: this is a kernel-owned page table, accessed through the scratch window.
    unsafe {
        page.add(index).write_volatile(value);
        asm!("invlpg [{}]", in(reg) address, options(nostack, preserves_flags));
    }
    Some(())
}

/// Apply section permissions, remove writable physical aliases, and set CR0.WP.
pub fn initialize(root: u64) -> Option<bool> {
    let nx = __cpuid(0x8000_0000).eax >= 0x8000_0001
        && __cpuid(0x8000_0001).edx & (1 << 20) != 0;
    if nx {
        // SAFETY: CPUID advertises NX and long mode already requires EFER.
        unsafe {
            let (low, high): (u32, u32);
            asm!("rdmsr", in("ecx") 0xc000_0080u32, out("eax") low, out("edx") high, options(nostack));
            asm!("wrmsr", in("ecx") 0xc000_0080u32, in("eax") low | (1 << 11), in("edx") high, options(nostack));
        }
    }
    let text = (&raw const __text_start).addr();
    let rodata = (&raw const __rodata_start).addr();
    let data = (&raw const __data_start).addr();
    let end = (&raw const __kernel_end).addr();
    if text != 0xffff_ffff_8000_0000 || !(text < rodata && rodata < data && data <= end)
        || [text, rodata, data, end].iter().any(|a| a & (PAGE - 1) != 0)
    {
        return None;
    }
    let mut window = Window::install(root)?;
    let mut first_physical = None;
    for address in (text..end).step_by(PAGE) {
        let (table, index, entry) = leaf(root, address, &mut window)?;
        if address < data {
            let first = *first_physical.get_or_insert(entry & ADDRESS);
            if (entry & ADDRESS) != first.checked_add((address - text) as u64)? {
                return None;
            }
        }
        let mut value = (entry | 1) & !(2 | 4 | NX);
        if address >= data {
            value |= 2;
        }
        if nx && address >= rodata {
            value |= NX;
        }
        update(table, index, value, address, &mut window)?;
    }
    for address in ((STACK_TOP - STACK_PAGES * PAGE)..STACK_TOP).step_by(PAGE) {
        let (table, index, entry) = leaf(root, address, &mut window)?;
        update(table, index, (entry | 2) & !4 | if nx { NX } else { 0 }, address, &mut window)?;
    }
    let first = first_physical?;
    READ_ONLY_START.store(first, Ordering::Relaxed);
    READ_ONLY_END.store(first.checked_add((data - text) as u64)?, Ordering::Release);
    window.remove_sealed_aliases();
    // SAFETY: the current stack and mutable kernel sections are now writable.
    unsafe {
        let mut cr0: u64;
        asm!("mov {}, cr0", out(reg) cr0, options(nostack, preserves_flags));
        asm!("mov cr0, {}", in(reg) cr0 | (1 << 16), options(nostack, preserves_flags));
        asm!("mov {}, cr0", out(reg) cr0, options(nostack, preserves_flags));
        if cr0 & (1 << 16) == 0 { return None; }
    }
    Some(nx)
}
