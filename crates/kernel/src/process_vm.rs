//! Per-process user mappings. All page-table and data pages have one owner.
use crate::{
    firmware_mapping::Window,
    page_allocator::PHYSICAL_ADDRESS_LIMIT,
    user_process::{nx_enabled, parse_elf},
};
use alloc::{
    alloc::{Layout, alloc, dealloc},
    vec::Vec,
};
use core::{
    ptr::{self, NonNull},
    sync::atomic::{AtomicU64, AtomicUsize, Ordering},
};

const PAGE: usize = 4096;
const MASK: u64 = 0x000f_ffff_ffff_f000;
const NX: u64 = 1 << 63;
const STACK_TOP: usize = 0x0000_7fff_ffff_f000;
const STACK_PAGES: usize = 4;
const STACK_STRIDE: usize = (STACK_PAGES + 1) * PAGE;
const MAP_BASE: usize = 0x0000_0001_0000_0000;
const MAP_END: usize = 0x0000_6000_0000_0000;
const MAX_MAP_BYTES: usize = 1 << 30;
const MAX_SHARED_BYTES: usize = 16 << 20;
const COW: u64 = 1 << 9;
static PRESSURE_DENIALS: AtomicU64 = AtomicU64::new(0);

/// Keep a small physical reserve available for kernel work and process cleanup.
pub fn pressure_statistics() -> [u64; 3] {
    let allocator = unsafe { &*ptr::addr_of!(crate::PAGE_ALLOCATOR) };
    let reserve =
        (allocator.managed_bytes() / 32).clamp(16 * PAGE as u64, 1 << 20) & !(PAGE as u64 - 1);
    [
        allocator.free_bytes(),
        reserve,
        PRESSURE_DENIALS.load(Ordering::Relaxed),
    ]
}

#[derive(Clone, Copy)]
struct Region {
    start: usize,
    end: usize,
    writable: bool,
    executable: bool,
    stack: Option<usize>,
    anonymous: bool,
    shared: bool,
}

struct SharedFrame {
    references: AtomicUsize,
    physical: u64,
}

struct FrameRef(NonNull<SharedFrame>);

impl FrameRef {
    fn new(physical: u64) -> Result<Self, ()> {
        let pointer: NonNull<SharedFrame> =
            NonNull::new(unsafe { alloc(Layout::new::<SharedFrame>()) }.cast()).ok_or(())?;
        unsafe {
            pointer.as_ptr().write(SharedFrame {
                references: AtomicUsize::new(1),
                physical,
            })
        };
        Ok(Self(pointer))
    }
}

impl Clone for FrameRef {
    fn clone(&self) -> Self {
        let old = unsafe { self.0.as_ref() }
            .references
            .fetch_add(1, Ordering::Relaxed);
        assert!(old < usize::MAX / 2, "frame reference overflow");
        Self(self.0)
    }
}

impl Drop for FrameRef {
    fn drop(&mut self) {
        let frame = unsafe { self.0.as_ref() };
        if frame.references.fetch_sub(1, Ordering::AcqRel) == 1 {
            let allocator = unsafe { &mut *ptr::addr_of_mut!(crate::PAGE_ALLOCATOR) };
            assert!(
                allocator.free_page(frame.physical).is_ok(),
                "invalid shared frame release"
            );
            unsafe { dealloc(self.0.as_ptr().cast(), Layout::new::<SharedFrame>()) };
        }
    }
}

struct Mapping {
    address: usize,
    physical: u64,
    shared: Option<FrameRef>,
}

pub struct AddressSpace {
    root: u64,
    kernel_root: u64,
    nx: u64,
    owned: Vec<u64>,
    regions: Vec<Region>,
    mappings: Vec<Mapping>,
}

fn allocate(window: &mut Window) -> Result<u64, ()> {
    let allocator = unsafe { &mut *ptr::addr_of_mut!(crate::PAGE_ALLOCATOR) };
    let page = allocator.allocate_page(PHYSICAL_ADDRESS_LIMIT).ok_or(())?;
    if let Some(p) = window.map_ram_page(0, page) {
        unsafe { ptr::write_bytes(p, 0, PAGE) };
        Ok(page)
    } else {
        let _ = allocator.free_page(page);
        Err(())
    }
}

fn entry(table: u64, index: usize, window: &mut Window) -> Result<u64, ()> {
    let page = window.map_ram_page(0, table).ok_or(())?;
    Ok(unsafe { page.cast::<u64>().add(index).read_volatile() })
}

fn put(table: u64, index: usize, value: u64, window: &mut Window) -> Result<(), ()> {
    let page = window.map_ram_page(0, table).ok_or(())?;
    unsafe { page.cast::<u64>().add(index).write_volatile(value) };
    Ok(())
}

impl AddressSpace {
    fn new(kernel_root: u64) -> Result<Self, ()> {
        let mut space = Self {
            root: 0,
            kernel_root,
            nx: if nx_enabled() { NX } else { 0 },
            owned: Vec::new(),
            regions: Vec::new(),
            mappings: Vec::new(),
        };
        let mut window = Window::install(kernel_root).ok_or(())?;
        space.root = space.page(&mut window)?;
        // The upper half contains only supervisor mappings. Copy it before
        // remapping the scratch window to the new root.
        let source = window.map_ram_page(0, kernel_root).ok_or(())?;
        let mut upper = [0u64; 256];
        unsafe { ptr::copy_nonoverlapping(source.cast::<u64>().add(256), upper.as_mut_ptr(), 256) };
        let target = window.map_ram_page(0, space.root).ok_or(())?;
        unsafe { ptr::copy_nonoverlapping(upper.as_ptr(), target.cast::<u64>().add(256), 256) };
        Ok(space)
    }

    fn page(&mut self, window: &mut Window) -> Result<u64, ()> {
        self.owned.try_reserve(1).map_err(|_| ())?;
        let page = allocate(window)?;
        self.owned.push(page);
        Ok(page)
    }

    fn user_page(&mut self, window: &mut Window) -> Result<u64, ()> {
        let [free, reserve, _] = pressure_statistics();
        if free <= reserve {
            PRESSURE_DENIALS.fetch_add(1, Ordering::Relaxed);
            return Err(());
        }
        self.page(window)
    }

    fn release(&mut self, page: u64) {
        let index = self
            .owned
            .iter()
            .position(|&p| p == page)
            .expect("owned user page");
        self.owned.swap_remove(index);
        let allocator = unsafe { &mut *ptr::addr_of_mut!(crate::PAGE_ALLOCATOR) };
        assert!(
            allocator.free_page(page).is_ok(),
            "invalid user page release"
        );
    }

    fn leaf(&mut self, address: usize, window: &mut Window) -> Result<(u64, usize), ()> {
        if address & (PAGE - 1) != 0 || address >= 0x0000_8000_0000_0000 {
            return Err(());
        }
        let indices = [
            (address >> 39) & 511,
            (address >> 30) & 511,
            (address >> 21) & 511,
        ];
        let mut table = self.root;
        for index in indices {
            let mut value = entry(table, index, window)?;
            if value & 1 == 0 {
                let child = self.page(window)?;
                value = child | 7;
                put(table, index, value, window)?;
            } else if value & 0x84 != 4 {
                return Err(());
            }
            table = value & MASK;
        }
        let index = (address >> 12) & 511;
        if entry(table, index, window)? & 1 != 0 {
            return Err(());
        }
        Ok((table, index))
    }

    fn map_page(
        &mut self,
        address: usize,
        writable: bool,
        executable: bool,
        window: &mut Window,
    ) -> Result<u64, ()> {
        self.mappings.try_reserve(1).map_err(|_| ())?;
        let (table, index) = self.leaf(address, window)?;
        let page = self.user_page(window)?;
        let flags = 5 | if writable { 2 } else { 0 } | if executable { 0 } else { self.nx };
        put(table, index, page | flags, window)?;
        self.mappings.push(Mapping {
            address,
            physical: page,
            shared: None,
        });
        Ok(page)
    }

    fn map_reference(
        &mut self,
        address: usize,
        physical: u64,
        flags: u64,
        reference: FrameRef,
        window: &mut Window,
    ) -> Result<(), ()> {
        self.mappings.try_reserve(1).map_err(|_| ())?;
        let (table, index) = self.leaf(address, window)?;
        put(table, index, physical | flags, window)?;
        self.mappings.push(Mapping {
            address,
            physical,
            shared: Some(reference),
        });
        Ok(())
    }

    fn walk(&self, address: usize, window: &mut Window) -> Result<([u64; 4], [usize; 4]), ()> {
        if address >= 0x0000_8000_0000_0000 {
            return Err(());
        }
        let indices = [
            (address >> 39) & 511,
            (address >> 30) & 511,
            (address >> 21) & 511,
            (address >> 12) & 511,
        ];
        let mut tables = [self.root, 0, 0, 0];
        for level in 0..3 {
            let value = entry(tables[level], indices[level], window)?;
            if value & 0x85 != 5 {
                return Err(());
            }
            tables[level + 1] = value & MASK;
        }
        Ok((tables, indices))
    }

    fn unmap_page(&mut self, address: usize, window: &mut Window) {
        let Ok((tables, indices)) = self.walk(address, window) else {
            return;
        };
        let leaf = entry(tables[3], indices[3], window).unwrap();
        if leaf & 1 == 0 {
            return;
        }
        put(tables[3], indices[3], 0, window).unwrap();
        let index = self
            .mappings
            .iter()
            .position(|m| m.address == address)
            .expect("tracked user mapping");
        let mapping = self.mappings.swap_remove(index);
        if mapping.shared.is_none() {
            self.release(leaf & MASK);
        }
        drop(mapping);
        for level in (1..=3).rev() {
            let page = window.map_ram_page(0, tables[level]).unwrap();
            let empty =
                (0..512).all(|i| unsafe { page.cast::<u64>().add(i).read_volatile() } & 1 == 0);
            if !empty {
                break;
            }
            put(tables[level - 1], indices[level - 1], 0, window).unwrap();
            self.release(tables[level]);
        }
    }

    pub fn load(image: &[u8], kernel_root: u64) -> Result<(Self, usize), ()> {
        let (entry_point, segments, count) = parse_elf(image).ok_or(())?;
        let mut space = Self::new(kernel_root)?;
        let mut window = Window::install(kernel_root).ok_or(())?;
        space.regions.try_reserve(count + 1).map_err(|_| ())?;
        for segment in &segments[..count] {
            let start = segment.address as usize & !(PAGE - 1);
            let end = (segment.address + segment.memory_size) as usize;
            let writable = segment.flags & 2 != 0;
            let executable = segment.flags & 1 != 0;
            for address in (start..end.next_multiple_of(PAGE)).step_by(PAGE) {
                let physical = space.map_page(address, writable, executable, &mut window)?;
                let from = address.max(segment.address as usize);
                let to = (address + PAGE).min((segment.address + segment.file_size) as usize);
                if from < to {
                    let offset = (segment.offset + from as u64 - segment.address) as usize;
                    let page = window.map_ram_page(0, physical).ok_or(())?;
                    unsafe {
                        ptr::copy_nonoverlapping(
                            image.as_ptr().add(offset),
                            page.add(from - address),
                            to - from,
                        );
                    }
                }
            }
            space.regions.push(Region {
                start,
                end,
                writable,
                executable,
                stack: None,
                anonymous: false,
                shared: false,
            });
        }
        Ok((space, entry_point as usize))
    }

    pub fn root(&self) -> u64 {
        self.root
    }

    pub fn owned_bytes(&self) -> usize {
        (self.owned.len() + self.mappings.iter().filter(|m| m.shared.is_some()).count()) * PAGE
    }

    /// Clone page tables, sharing read-only and explicitly shared pages.
    /// Writable private pages become copy-on-write in both address spaces.
    pub fn fork(&mut self) -> Result<Self, ()> {
        let mut child = Self::new(self.kernel_root)?;
        child
            .regions
            .try_reserve(self.regions.len())
            .map_err(|_| ())?;
        child.regions.extend_from_slice(&self.regions);
        let mut window = Window::install(self.kernel_root).ok_or(())?;
        for i in 0..self.mappings.len() {
            let address = self.mappings[i].address;
            let physical = self.mappings[i].physical;
            let region = self
                .regions
                .iter()
                .find(|r| (r.start..r.end).contains(&address))
                .copied()
                .ok_or(())?;
            let (tables, indices) = self.walk(address, &mut window)?;
            let leaf = entry(tables[3], indices[3], &mut window)?;
            if leaf & 1 == 0 || leaf & MASK != physical {
                return Err(());
            }
            if self.mappings[i].shared.is_none() {
                let reference = FrameRef::new(physical)?;
                let owned = self
                    .owned
                    .iter()
                    .position(|&p| p == physical)
                    .expect("owned frame");
                self.owned.swap_remove(owned);
                self.mappings[i].shared = Some(reference);
            }
            let reference = self.mappings[i].shared.as_ref().unwrap().clone();
            let mut flags = leaf & !MASK;
            if region.writable && !region.shared {
                flags = (flags & !2) | COW;
            }
            child.map_reference(address, physical, flags, reference, &mut window)?;
            put(tables[3], indices[3], physical | flags, &mut window)?;
        }
        Ok(child)
    }

    pub fn stack(&mut self, slot: usize) -> Result<usize, ()> {
        let displacement = slot.checked_mul(STACK_STRIDE).ok_or(())?;
        let top = STACK_TOP.checked_sub(displacement).ok_or(())?;
        let start = top.checked_sub(STACK_PAGES * PAGE).ok_or(())?;
        if start < 0x0000_7000_0000_0000
            || self.regions.iter().any(|r| start < r.end && top > r.start)
        {
            return Err(());
        }
        self.regions.try_reserve(1).map_err(|_| ())?;
        let mut window = Window::install(self.kernel_root).ok_or(())?;
        for address in (start..top).step_by(PAGE) {
            if self.map_page(address, true, false, &mut window).is_err() {
                for previous in (start..address).step_by(PAGE) {
                    self.unmap_page(previous, &mut window);
                }
                return Err(());
            }
        }
        self.regions.push(Region {
            start,
            end: top,
            writable: true,
            executable: false,
            stack: Some(slot),
            anonymous: false,
            shared: false,
        });
        Ok(top)
    }

    pub fn free_stack(&mut self, slot: usize) {
        let Some(index) = self.regions.iter().position(|r| r.stack == Some(slot)) else {
            return;
        };
        let region = self.regions.swap_remove(index);
        let mut window = Window::install(self.kernel_root).expect("mapping window");
        for address in (region.start..region.end).step_by(PAGE) {
            self.unmap_page(address, &mut window);
        }
    }

    /// Reserve a private, non-executable user range. Pages are committed on demand.
    pub fn map_anonymous(
        &mut self,
        length: usize,
        writable: bool,
        shared: bool,
    ) -> Result<usize, ()> {
        if length == 0 || length > MAX_MAP_BYTES || shared && length > MAX_SHARED_BYTES {
            return Err(());
        }
        let length = length.checked_add(PAGE - 1).ok_or(())? & !(PAGE - 1);
        let mut start = MAP_BASE;
        loop {
            let end = start
                .checked_add(length)
                .filter(|&end| end <= MAP_END)
                .ok_or(())?;
            if let Some(region) = self.regions.iter().find(|r| start < r.end && end > r.start) {
                start = region.end.checked_add(PAGE - 1).ok_or(())? & !(PAGE - 1);
                continue;
            }
            self.regions.try_reserve(1).map_err(|_| ())?;
            self.regions.push(Region {
                start,
                end,
                writable,
                executable: false,
                stack: None,
                anonymous: true,
                shared,
            });
            // Shared ranges are committed before fork so both processes inherit
            // the same backing even when neither has touched the range.
            if shared {
                let mut window = Window::install(self.kernel_root).ok_or(())?;
                for page in (start..end).step_by(PAGE) {
                    if self.map_page(page, writable, false, &mut window).is_err() {
                        for previous in (start..page).step_by(PAGE) {
                            self.unmap_page(previous, &mut window);
                        }
                        self.regions.pop();
                        return Err(());
                    }
                }
            }
            return Ok(start);
        }
    }

    /// Remove an entire anonymous reservation or a page-aligned part of it.
    pub fn unmap_anonymous(&mut self, start: usize, length: usize) -> Result<(), ()> {
        if start & (PAGE - 1) != 0 || length == 0 {
            return Err(());
        }
        let length = length.checked_add(PAGE - 1).ok_or(())? & !(PAGE - 1);
        let end = start.checked_add(length).ok_or(())?;
        let index = self
            .regions
            .iter()
            .position(|r| r.anonymous && start >= r.start && end <= r.end)
            .ok_or(())?;
        let region = self.regions[index];
        if start > region.start && end < region.end {
            self.regions.try_reserve(1).map_err(|_| ())?;
        }
        let mut window = Window::install(self.kernel_root).ok_or(())?;
        for page in (start..end).step_by(PAGE) {
            self.unmap_page(page, &mut window);
        }
        self.regions.swap_remove(index);
        if region.start < start {
            self.regions.push(Region {
                end: start,
                ..region
            });
        }
        if end < region.end {
            self.regions.push(Region {
                start: end,
                ..region
            });
        }
        Ok(())
    }

    /// Resolve demand-zero and copy-on-write faults.
    pub fn resolve_fault(&mut self, address: usize, error: u64) -> bool {
        if error & (1 << 4) != 0 {
            return false;
        }
        let page = address & !(PAGE - 1);
        if error & 3 == 3 {
            let Some(region) = self
                .regions
                .iter()
                .find(|r| (r.start..r.end).contains(&address) && r.writable && !r.shared)
            else {
                return false;
            };
            let _ = region;
            let Some(mut window) = Window::install(self.kernel_root) else {
                return false;
            };
            let Ok((tables, indices)) = self.walk(page, &mut window) else {
                return false;
            };
            let Ok(leaf) = entry(tables[3], indices[3], &mut window) else {
                return false;
            };
            if leaf & (1 | COW) != 1 | COW {
                return false;
            }
            let Some(index) = self
                .mappings
                .iter()
                .position(|m| m.address == page && m.shared.is_some())
            else {
                return false;
            };
            let Ok(physical) = self.user_page(&mut window) else {
                return false;
            };
            let Some(source) = window.map_ram_page(0, leaf & MASK) else {
                self.release(physical);
                return false;
            };
            let Some(target) = window.map_ram_page(1, physical) else {
                self.release(physical);
                return false;
            };
            unsafe { ptr::copy_nonoverlapping(source, target, PAGE) };
            if put(
                tables[3],
                indices[3],
                physical | ((leaf & !MASK & !COW) | 2),
                &mut window,
            )
            .is_err()
            {
                self.release(physical);
                return false;
            }
            self.mappings[index].physical = physical;
            self.mappings[index].shared = None;
            return true;
        }
        if error & 1 != 0 {
            return false;
        }
        let Some(region) = self
            .regions
            .iter()
            .find(|r| {
                r.anonymous && (r.start..r.end).contains(&address) && (error & 2 == 0 || r.writable)
            })
            .copied()
        else {
            return false;
        };
        let mut window = match Window::install(self.kernel_root) {
            Some(w) => w,
            None => return false,
        };
        self.map_page(page, region.writable, false, &mut window)
            .is_ok()
    }

    pub fn executable(&self, address: usize) -> bool {
        self.regions
            .iter()
            .any(|r| r.executable && (r.start..r.end).contains(&address))
    }

    pub fn valid(&self, address: usize, length: usize, write: bool) -> bool {
        if length == 0 {
            return true;
        }
        let Some(end) = address.checked_add(length) else {
            return false;
        };
        self.regions
            .iter()
            .any(|r| address >= r.start && end <= r.end && (!write || r.writable))
    }

    fn copy(
        &mut self,
        address: usize,
        buffer: *mut u8,
        length: usize,
        write: bool,
    ) -> Result<(), ()> {
        if !self.valid(address, length, write) {
            return Err(());
        }
        let mut window = Window::install(self.kernel_root).ok_or(())?;
        let mut done = 0;
        while done < length {
            let at = address + done;
            let present = self
                .walk(at, &mut window)
                .ok()
                .and_then(|(tables, indices)| entry(tables[3], indices[3], &mut window).ok())
                .is_some_and(|leaf| leaf & 1 != 0);
            if !present && !self.resolve_fault(at, if write { 2 } else { 0 }) {
                return Err(());
            }
            let (tables, indices) = self.walk(at, &mut window)?;
            let leaf = entry(tables[3], indices[3], &mut window)?;
            if write && leaf & 2 == 0 {
                if !self.resolve_fault(at, 3) {
                    return Err(());
                }
            }
            let (tables, indices) = self.walk(at, &mut window)?;
            let leaf = entry(tables[3], indices[3], &mut window)?;
            if leaf & 5 != 5 || write && leaf & 2 == 0 {
                return Err(());
            }
            let page = window.map_ram_page(0, leaf & MASK).ok_or(())?;
            let offset = at & (PAGE - 1);
            let count = (PAGE - offset).min(length - done);
            unsafe {
                if write {
                    ptr::copy_nonoverlapping(buffer.add(done), page.add(offset), count);
                } else {
                    ptr::copy_nonoverlapping(page.add(offset), buffer.add(done), count);
                }
            }
            done += count;
        }
        Ok(())
    }

    pub fn read(&mut self, address: usize, out: &mut [u8]) -> Result<(), ()> {
        self.copy(address, out.as_mut_ptr(), out.len(), false)
    }
    pub fn write(&mut self, address: usize, bytes: &[u8]) -> Result<(), ()> {
        self.copy(address, bytes.as_ptr() as *mut u8, bytes.len(), true)
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        let allocator = unsafe { &mut *ptr::addr_of_mut!(crate::PAGE_ALLOCATOR) };
        for page in self.owned.drain(..).rev() {
            assert!(
                allocator.free_page(page).is_ok(),
                "invalid address-space release"
            );
        }
    }
}
