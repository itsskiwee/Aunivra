//! Demand-backed kernel allocations and guarded stacks for the x86-64 kernel.
use crate::{firmware_mapping::Window, page_allocator::PHYSICAL_ADDRESS_LIMIT, sync::SpinLock};
use core::{
    alloc::{GlobalAlloc, Layout},
    arch::asm,
    ptr,
};

const PAGE: usize = 4096;
// A separate PML4 slot, shared by all user roots. Virtual space is reserved
// cheaply; physical pages and lower-level tables are allocated on demand.
const BASE: usize = 0xffff_ff00_0000_0000;
const PAGES: usize = 131_072;
const MASK: u64 = 0x000f_ffff_ffff_f000;
const CLASSES: [usize; 6] = [64, 128, 256, 512, 1024, 2048];

#[repr(C)]
struct Slab {
    next: usize,
    prev: usize,
    free: usize,
    used: usize,
    class: usize,
}

struct Heap {
    root: u64,
    nx: u64,
    bits: [u64; PAGES / 64],
    hint: usize,
    slabs: [usize; CLASSES.len()],
    pages: usize,
}

static HEAP: SpinLock<Heap> = SpinLock::new(Heap {
    root: 0,
    nx: 0,
    bits: [0; PAGES / 64],
    hint: 0,
    slabs: [0; CLASSES.len()],
    pages: 0,
});

struct KernelAllocator;
#[global_allocator]
static ALLOCATOR: KernelAllocator = KernelAllocator;

pub fn initialize(root: u64) -> Result<(), ()> {
    let mut heap = HEAP.lock();
    if heap.root != 0 {
        return Ok(());
    }
    let mut window = Window::install(root).ok_or(())?;
    let mut efer: u32;
    unsafe {
        asm!("rdmsr", in("ecx") 0xc000_0080u32, out("eax") efer, out("edx") _, options(nostack));
    }
    heap.nx = if efer & (1 << 11) != 0 { 1 << 63 } else { 0 };
    // Keep this PML4 entry for the lifetime of the kernel. Every subsequently
    // created user root copies it, including when the heap is currently empty.
    ensure_table(root, (BASE >> 39) & 511, &mut window)?;
    heap.root = root;
    Ok(())
}

fn read_entry(table: u64, index: usize, window: &mut Window) -> Result<u64, ()> {
    let page = window.map_ram_page(0, table).ok_or(())?;
    Ok(unsafe { page.cast::<u64>().add(index).read_volatile() })
}

fn write_entry(table: u64, index: usize, value: u64, window: &mut Window) -> Result<(), ()> {
    let page = window.map_ram_page(0, table).ok_or(())?;
    unsafe { page.cast::<u64>().add(index).write_volatile(value) };
    Ok(())
}

fn allocate_physical(window: &mut Window) -> Result<u64, ()> {
    let allocator = unsafe { &mut *ptr::addr_of_mut!(crate::PAGE_ALLOCATOR) };
    let page = allocator.allocate_page(PHYSICAL_ADDRESS_LIMIT).ok_or(())?;
    if let Some(address) = window.map_ram_page(0, page) {
        unsafe { ptr::write_bytes(address, 0, PAGE) };
        Ok(page)
    } else {
        let _ = allocator.free_page(page);
        Err(())
    }
}

fn free_physical(page: u64) {
    let allocator = unsafe { &mut *ptr::addr_of_mut!(crate::PAGE_ALLOCATOR) };
    assert!(
        allocator.free_page(page).is_ok(),
        "invalid heap page release"
    );
}

fn ensure_table(table: u64, index: usize, window: &mut Window) -> Result<u64, ()> {
    let entry = read_entry(table, index, window)?;
    if entry & 1 != 0 {
        return if entry & 0x80 == 0 {
            Ok(entry & MASK)
        } else {
            Err(())
        };
    }
    let page = allocate_physical(window)?;
    if write_entry(table, index, page | 3, window).is_err() {
        free_physical(page);
        return Err(());
    }
    Ok(page)
}

fn invalidate(address: usize) {
    unsafe { asm!("invlpg [{0}]", in(reg) address, options(nostack, preserves_flags)) };
}

fn empty_table(table: u64, window: &mut Window) -> bool {
    let Some(page) = window.map_ram_page(0, table) else {
        return false;
    };
    (0..512).all(|i| unsafe { page.cast::<u64>().add(i).read_volatile() } & 1 == 0)
}

impl Heap {
    fn bit(&self, i: usize) -> bool {
        self.bits[i / 64] & (1 << (i % 64)) != 0
    }
    fn mark(&mut self, i: usize, value: bool) {
        let mask = 1 << (i % 64);
        if value {
            self.bits[i / 64] |= mask;
        } else {
            self.bits[i / 64] &= !mask;
        }
    }

    fn reserve(&mut self, count: usize, align: usize) -> Option<usize> {
        if count == 0 || count > PAGES {
            return None;
        }
        for (start, end) in [(self.hint, PAGES), (0, self.hint)] {
            let mut i = start;
            while i.checked_add(count)? <= end {
                i = i.next_multiple_of(align);
                if i + count > end {
                    break;
                }
                if let Some(busy) = (i..i + count).find(|&p| self.bit(p)) {
                    i = busy + 1;
                } else {
                    for p in i..i + count {
                        self.mark(p, true);
                    }
                    self.hint = (i + count) % PAGES;
                    return Some(i);
                }
            }
        }
        None
    }

    fn map(&mut self, index: usize) -> Result<(), ()> {
        let address = BASE + index * PAGE;
        let mut window = Window::install(self.root).ok_or(())?;
        let pdpt = ensure_table(self.root, (address >> 39) & 511, &mut window)?;
        let pd = ensure_table(pdpt, (address >> 30) & 511, &mut window)?;
        let pt = ensure_table(pd, (address >> 21) & 511, &mut window)?;
        let leaf = (address >> 12) & 511;
        if read_entry(pt, leaf, &mut window)? & 1 != 0 {
            return Err(());
        }
        let page = allocate_physical(&mut window)?;
        if write_entry(pt, leaf, page | 3 | self.nx, &mut window).is_err() {
            free_physical(page);
            return Err(());
        }
        invalidate(address);
        self.pages += 1;
        Ok(())
    }

    fn unmap(&mut self, index: usize) {
        let address = BASE + index * PAGE;
        let mut window = Window::install(self.root).expect("kernel mapping window");
        let pdpt = read_entry(self.root, (address >> 39) & 511, &mut window).unwrap() & MASK;
        let pd_index = (address >> 30) & 511;
        let pd = read_entry(pdpt, pd_index, &mut window).unwrap() & MASK;
        if pd == 0 {
            return;
        }
        let pt_index = (address >> 21) & 511;
        let pt = read_entry(pd, pt_index, &mut window).unwrap() & MASK;
        if pt == 0 {
            return;
        }
        let leaf = (address >> 12) & 511;
        let entry = read_entry(pt, leaf, &mut window).unwrap();
        if entry & 1 == 0 {
            return;
        }
        write_entry(pt, leaf, 0, &mut window).unwrap();
        invalidate(address);
        free_physical(entry & MASK);
        self.pages -= 1;
        // The PML4 entry remains shared. Other empty tables can be reclaimed.
        if empty_table(pt, &mut window) {
            write_entry(pd, pt_index, 0, &mut window).unwrap();
            free_physical(pt);
            if empty_table(pd, &mut window) {
                write_entry(pdpt, pd_index, 0, &mut window).unwrap();
                free_physical(pd);
            }
        }
    }

    fn release(&mut self, start: usize, count: usize) {
        for i in start..start + count {
            self.unmap(i);
            self.mark(i, false);
        }
        self.hint = self.hint.min(start);
    }

    fn pages(&mut self, count: usize, align: usize, guard: bool) -> Option<usize> {
        if self.root == 0 {
            return None;
        }
        let reserved = count.checked_add(usize::from(guard))?;
        let start = self.reserve(reserved, align)?;
        let first = start + usize::from(guard);
        for i in first..first + count {
            if self.map(i).is_err() {
                self.release(start, reserved);
                return None;
            }
        }
        Some(BASE + first * PAGE)
    }

    fn small(&mut self, class: usize) -> Option<usize> {
        let size = CLASSES[class];
        let mut slab = self.slabs[class];
        while slab != 0 && unsafe { (*(slab as *const Slab)).free } == 0 {
            slab = unsafe { (*(slab as *const Slab)).next };
        }
        if slab == 0 {
            slab = self.pages(1, 1, false)?;
            let header = slab as *mut Slab;
            let next = self.slabs[class];
            unsafe {
                header.write(Slab {
                    next,
                    prev: 0,
                    free: 0,
                    used: 0,
                    class,
                });
                if next != 0 {
                    (*(next as *mut Slab)).prev = slab;
                }
                for offset in (size..PAGE).step_by(size).rev() {
                    let slot = (slab + offset) as *mut usize;
                    slot.write((*header).free);
                    (*header).free = slot as usize;
                }
            }
            self.slabs[class] = slab;
        }
        unsafe {
            let header = &mut *(slab as *mut Slab);
            let slot = header.free;
            header.free = (slot as *const usize).read();
            header.used += 1;
            Some(slot)
        }
    }

    fn free_small(&mut self, address: usize) {
        let base = address & !(PAGE - 1);
        unsafe {
            let header = &mut *(base as *mut Slab);
            (address as *mut usize).write(header.free);
            header.free = address;
            header.used -= 1;
            if header.used == 0 {
                if header.prev == 0 {
                    self.slabs[header.class] = header.next;
                } else {
                    (*(header.prev as *mut Slab)).next = header.next;
                }
                if header.next != 0 {
                    (*(header.next as *mut Slab)).prev = header.prev;
                }
                self.release((base - BASE) / PAGE, 1);
            }
        }
    }
}

fn class_for(layout: Layout) -> Option<usize> {
    let size = layout
        .size()
        .max(layout.align())
        .max(64)
        .next_power_of_two();
    CLASSES.iter().position(|&class| class >= size)
}

unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut heap = HEAP.lock();
        let address = if let Some(class) = class_for(layout) {
            heap.small(class)
        } else {
            let count = layout.size().max(1).div_ceil(PAGE);
            let align = (layout.align() / PAGE).max(1);
            heap.pages(count, align, false)
        };
        address.unwrap_or(0) as *mut u8
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        let mut heap = HEAP.lock();
        let address = pointer as usize;
        if class_for(layout).is_some() {
            heap.free_small(address);
        } else {
            heap.release((address - BASE) / PAGE, layout.size().max(1).div_ceil(PAGE));
        }
    }
}

pub struct KernelStack {
    base: usize,
    pages: usize,
}

impl KernelStack {
    pub fn new() -> Option<Self> {
        let pages = 2;
        let base = HEAP.lock().pages(pages, 1, true)?;
        Some(Self { base, pages })
    }
    pub fn top(&self) -> usize {
        self.base + self.pages * PAGE
    }
}

impl Drop for KernelStack {
    fn drop(&mut self) {
        HEAP.lock()
            .release((self.base - BASE) / PAGE - 1, self.pages + 1);
    }
}

pub fn mapped_bytes() -> usize {
    HEAP.lock().pages * PAGE
}
