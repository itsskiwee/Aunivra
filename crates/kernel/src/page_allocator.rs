//! Physical page allocation from the boot memory map.

use aunivra_boot_protocol::{MemoryRegion, MemoryType};

// Intel SDM Vol. 3A, 4.5: the initial 4 KiB paging granule.
const PAGE_SIZE: u64 = 4096;
const MAX_RANGES: usize = 256;
#[cfg(target_arch = "x86")]
const PHYSICAL_LIMIT: u64 = 1u64 << 32;
#[cfg(target_arch = "x86_64")]
// Intel SDM Vol. 3A, 4.5: physical addresses are at most 52 bits wide.
const PHYSICAL_LIMIT: u64 = 1u64 << 52;
pub const PHYSICAL_ADDRESS_LIMIT: u64 = PHYSICAL_LIMIT;

#[cfg(feature = "test-allocator")]
static mut TEST_ALLOCATOR: PageAllocator = PageAllocator::new();

#[derive(Clone, Copy, Default)]
struct Range {
    start: u64,
    end: u64,
}

pub struct PageAllocator {
    free: [Range; MAX_RANGES],
    free_count: usize,
    managed: [Range; MAX_RANGES],
    managed_count: usize,
    allocated: [Range; MAX_RANGES],
    allocated_count: usize,
    reclaimable: [Range; MAX_RANGES],
    reclaimable_count: usize,
    #[cfg(target_arch = "x86_64")]
    bitmap: Option<Bitmap>,
}

#[cfg(target_arch = "x86_64")]
struct Bitmap {
    words: *mut u64,
    pages: usize,
    free: usize,
    hint: usize,
}

// SAFETY: the bitmap storage is permanent kernel memory and is accessed only
// through the exclusive page-allocator lock.
#[cfg(target_arch = "x86_64")]
unsafe impl Send for Bitmap {}

/// Replace the bootstrap extent lists with a page bitmap once the kernel heap
/// is available and all boot-only memory has been reclaimed. The bitmap is
/// permanently owned by the physical allocator.
#[cfg(target_arch = "x86_64")]
pub fn enable_bitmap() -> Result<(), Error> {
    use core::{alloc::Layout, ptr};
    let pages = {
        let a = crate::PAGE_ALLOCATOR.lock();
        if a.bitmap.is_some() || a.reclaimable_count != 0 {
            return Err(Error::InvalidPage);
        }
        a.managed[..a.managed_count]
            .iter()
            .try_fold(0usize, |n, r| {
                n.checked_add(((r.end - r.start) / PAGE_SIZE) as usize)
            })
            .ok_or(Error::RangeCapacity)?
    };
    if pages == 0 {
        return Err(Error::InvalidPage);
    }
    let words = pages.div_ceil(64);
    let layout = Layout::array::<u64>(words).map_err(|_| Error::RangeCapacity)?;
    // Do not borrow PAGE_ALLOCATOR across this allocation. The heap obtains
    // its backing pages from the bootstrap allocator.
    let storage = unsafe { alloc::alloc::alloc(layout) }.cast::<u64>();
    if storage.is_null() {
        return Err(Error::RangeCapacity);
    }
    unsafe {
        ptr::write_bytes(storage, 0xff, words);
        let mut a = crate::PAGE_ALLOCATOR.lock();
        let mut bitmap = Bitmap {
            words: storage,
            pages,
            free: 0,
            hint: 0,
        };
        for range in &a.free[..a.free_count] {
            let first = a.bitmap_index(range.start).ok_or(Error::InvalidPage)?;
            let count = ((range.end - range.start) / PAGE_SIZE) as usize;
            for index in first..first + count {
                bitmap.mark(index, false);
            }
            bitmap.free += count;
        }
        a.bitmap = Some(bitmap);
    }
    Ok(())
}

#[cfg(target_arch = "x86_64")]
impl Bitmap {
    fn allocated(&self, index: usize) -> bool {
        unsafe { *self.words.add(index / 64) & (1 << (index % 64)) != 0 }
    }
    fn mark(&mut self, index: usize, allocated: bool) {
        unsafe {
            let word = &mut *self.words.add(index / 64);
            let mask = 1 << (index % 64);
            if allocated {
                *word |= mask;
            } else {
                *word &= !mask;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    RangeCapacity,
    InvalidPage,
}

impl PageAllocator {
    pub const fn new() -> Self {
        Self {
            free: [Range { start: 0, end: 0 }; MAX_RANGES],
            free_count: 0,
            managed: [Range { start: 0, end: 0 }; MAX_RANGES],
            managed_count: 0,
            allocated: [Range { start: 0, end: 0 }; MAX_RANGES],
            allocated_count: 0,
            reclaimable: [Range { start: 0, end: 0 }; MAX_RANGES],
            reclaimable_count: 0,
            #[cfg(target_arch = "x86_64")]
            bitmap: None,
        }
    }

    pub fn initialize(&mut self, regions: &[MemoryRegion]) -> Result<(), Error> {
        #[cfg(target_arch = "x86_64")]
        if self.bitmap.is_some() {
            return Err(Error::InvalidPage);
        }
        self.free_count = 0;
        self.managed_count = 0;
        self.allocated_count = 0;
        self.reclaimable_count = 0;
        let mut previous_end = None;
        for region in regions {
            let region_end = region
                .physical_base
                .checked_add(region.length)
                .ok_or(Error::InvalidPage)?;
            if region.length == 0
                || previous_end.is_some_and(|previous| region.physical_base < previous)
            {
                return Err(Error::InvalidPage);
            }
            previous_end = Some(region_end);
            let end = region_end.min(PHYSICAL_LIMIT);
            if region.physical_base >= PHYSICAL_LIMIT {
                continue;
            }
            let start = region
                .physical_base
                .checked_add(PAGE_SIZE - 1)
                .ok_or(Error::InvalidPage)?
                & !(PAGE_SIZE - 1);
            let end = end & !(PAGE_SIZE - 1);
            if start >= end {
                continue;
            }
            match region.kind {
                kind if kind == MemoryType::Usable as u32 => {
                    self.push_managed(Range { start, end })?;
                    self.push_free(Range { start, end })?;
                }
                kind if kind == MemoryType::BootInfo as u32
                    || kind == MemoryType::LoaderReclaimable as u32 =>
                {
                    self.push_managed(Range { start, end })?;
                    if self.reclaimable_count == MAX_RANGES {
                        return Err(Error::RangeCapacity);
                    }
                    self.reclaimable[self.reclaimable_count] = Range { start, end };
                    self.reclaimable_count += 1;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Return handoff metadata and loader-only memory after the identity map
    /// and every loader reference have been removed.
    pub fn reclaim_boot_memory(&mut self) -> Result<u64, Error> {
        let mut reclaimed = 0u64;
        for index in 0..self.reclaimable_count {
            let range = self.reclaimable[index];
            self.push_free(range)?;
            reclaimed = reclaimed
                .checked_add(range.end - range.start)
                .ok_or(Error::InvalidPage)?;
        }
        self.reclaimable_count = 0;
        Ok(reclaimed)
    }

    /// Allocate a page whose exclusive end does not exceed `max_address`.
    pub fn allocate_page(&mut self, max_address: u64) -> Option<u64> {
        #[cfg(target_arch = "x86_64")]
        if self.bitmap.is_some() {
            return self.allocate_bitmap(max_address);
        }
        let range = self.free[..self.free_count].first()?;
        let address = range.start;
        let next = address.checked_add(PAGE_SIZE)?;
        if next > max_address {
            return None;
        }
        self.push_allocated(Range {
            start: address,
            end: next,
        })
        .ok()?;
        self.free[0].start = next;
        if next == self.free[0].end {
            self.remove_free(0);
        }
        Some(address)
    }

    /// Allocate a physically contiguous, 2 MiB aligned x86-64 large page.
    /// Every constituent page remains individually owned and releasable.
    #[cfg(target_arch = "x86_64")]
    pub fn allocate_large_page(&mut self) -> Option<u64> {
        const LARGE: u64 = 1 << 21;
        const PAGES: usize = (LARGE / PAGE_SIZE) as usize;
        let bitmap = self.bitmap.as_ref()?;
        if bitmap.free < PAGES {
            return None;
        }
        let mut found = None;
        for range in &self.managed[..self.managed_count] {
            let mut address = range.start.checked_add(LARGE - 1)? & !(LARGE - 1);
            while address.checked_add(LARGE)? <= range.end {
                let index = self.bitmap_index(address)?;
                if (index..index + PAGES).all(|i| !bitmap.allocated(i)) {
                    found = Some((address, index));
                    break;
                }
                address += LARGE;
            }
            if found.is_some() {
                break;
            }
        }
        let (address, index) = found?;
        let bitmap = self.bitmap.as_mut()?;
        for i in index..index + PAGES {
            bitmap.mark(i, true);
        }
        bitmap.free -= PAGES;
        bitmap.hint = (index + PAGES) % bitmap.pages;
        Some(address)
    }

    pub fn free_page(&mut self, address: u64) -> Result<(), Error> {
        if address & (PAGE_SIZE - 1) != 0 {
            return Err(Error::InvalidPage);
        }
        #[cfg(target_arch = "x86_64")]
        if self.bitmap.is_some() {
            let index = self.bitmap_index(address).ok_or(Error::InvalidPage)?;
            let bitmap = self.bitmap.as_mut().unwrap();
            if !bitmap.allocated(index) {
                return Err(Error::InvalidPage);
            }
            bitmap.mark(index, false);
            bitmap.free += 1;
            bitmap.hint = bitmap.hint.min(index);
            return Ok(());
        }
        let Some(index) = self.allocated[..self.allocated_count]
            .iter()
            .position(|range| address >= range.start && address < range.end)
        else {
            return Err(Error::InvalidPage);
        };
        let end = address.checked_add(PAGE_SIZE).ok_or(Error::InvalidPage)?;
        let range = self.allocated[index];
        if address > range.start && end < range.end && self.allocated_count == MAX_RANGES {
            return Err(Error::RangeCapacity);
        }
        self.push_free(Range {
            start: address,
            end,
        })?;
        if address == range.start && end == range.end {
            self.remove_allocated(index);
        } else if address == range.start {
            self.allocated[index].start = end;
        } else if end == range.end {
            self.allocated[index].end = address;
        } else {
            for current in (index + 1..self.allocated_count).rev() {
                self.allocated[current + 1] = self.allocated[current];
            }
            self.allocated[index].end = address;
            self.allocated[index + 1] = Range {
                start: end,
                end: range.end,
            };
            self.allocated_count += 1;
        }
        Ok(())
    }

    pub fn free_bytes(&self) -> u64 {
        #[cfg(target_arch = "x86_64")]
        if let Some(bitmap) = &self.bitmap {
            return bitmap.free as u64 * PAGE_SIZE;
        }
        self.free[..self.free_count]
            .iter()
            .map(|range| range.end - range.start)
            .sum()
    }

    pub fn allocated_bytes(&self) -> u64 {
        #[cfg(target_arch = "x86_64")]
        if let Some(bitmap) = &self.bitmap {
            return (bitmap.pages - bitmap.free) as u64 * PAGE_SIZE;
        }
        self.allocated[..self.allocated_count]
            .iter()
            .map(|range| range.end - range.start)
            .sum()
    }

    pub fn managed_bytes(&self) -> u64 {
        self.managed[..self.managed_count]
            .iter()
            .map(|range| range.end - range.start)
            .sum()
    }

    pub fn reclaimable_bytes(&self) -> u64 {
        self.reclaimable[..self.reclaimable_count]
            .iter()
            .map(|range| range.end - range.start)
            .sum()
    }

    #[cfg(target_arch = "x86_64")]
    fn bitmap_index(&self, address: u64) -> Option<usize> {
        let mut index = 0;
        for range in &self.managed[..self.managed_count] {
            if (range.start..range.end).contains(&address) {
                return Some(index + ((address - range.start) / PAGE_SIZE) as usize);
            }
            index += ((range.end - range.start) / PAGE_SIZE) as usize;
        }
        None
    }

    #[cfg(target_arch = "x86_64")]
    fn bitmap_address(&self, mut index: usize) -> Option<u64> {
        for range in &self.managed[..self.managed_count] {
            let pages = ((range.end - range.start) / PAGE_SIZE) as usize;
            if index < pages {
                return Some(range.start + index as u64 * PAGE_SIZE);
            }
            index -= pages;
        }
        None
    }

    #[cfg(target_arch = "x86_64")]
    fn allocate_bitmap(&mut self, max_address: u64) -> Option<u64> {
        let bitmap = self.bitmap.as_ref()?;
        if bitmap.free == 0 {
            return None;
        }
        let found = (bitmap.hint..bitmap.pages)
            .chain(0..bitmap.hint)
            .find(|&i| {
                !bitmap.allocated(i)
                    && self
                        .bitmap_address(i)
                        .is_some_and(|address| address + PAGE_SIZE <= max_address)
            })?;
        let address = self.bitmap_address(found)?;
        let bitmap = self.bitmap.as_mut()?;
        bitmap.mark(found, true);
        bitmap.free -= 1;
        bitmap.hint = (found + 1) % bitmap.pages;
        Some(address)
    }

    fn push_managed(&mut self, range: Range) -> Result<(), Error> {
        let mut index = 0;
        while index < self.managed_count && self.managed[index].start < range.start {
            index += 1;
        }
        if (index > 0 && self.managed[index - 1].end > range.start)
            || (index < self.managed_count && range.end > self.managed[index].start)
        {
            return Err(Error::InvalidPage);
        }
        if index > 0 && self.managed[index - 1].end == range.start {
            self.managed[index - 1].end = range.end;
            if index < self.managed_count
                && self.managed[index - 1].end == self.managed[index].start
            {
                self.managed[index - 1].end = self.managed[index].end;
                self.remove_managed(index);
            }
            return Ok(());
        }
        if index < self.managed_count && range.end == self.managed[index].start {
            self.managed[index].start = range.start;
            return Ok(());
        }
        if self.managed_count == MAX_RANGES {
            return Err(Error::RangeCapacity);
        }
        for current in (index..self.managed_count).rev() {
            self.managed[current + 1] = self.managed[current];
        }
        self.managed[index] = range;
        self.managed_count += 1;
        Ok(())
    }

    fn remove_managed(&mut self, index: usize) {
        for current in index..self.managed_count - 1 {
            self.managed[current] = self.managed[current + 1];
        }
        self.managed_count -= 1;
    }

    fn push_allocated(&mut self, range: Range) -> Result<(), Error> {
        let mut index = 0;
        while index < self.allocated_count && self.allocated[index].start < range.start {
            index += 1;
        }
        if (index > 0 && self.allocated[index - 1].end > range.start)
            || (index < self.allocated_count && range.end > self.allocated[index].start)
        {
            return Err(Error::InvalidPage);
        }
        if index > 0 && self.allocated[index - 1].end == range.start {
            self.allocated[index - 1].end = range.end;
            if index < self.allocated_count
                && self.allocated[index - 1].end == self.allocated[index].start
            {
                self.allocated[index - 1].end = self.allocated[index].end;
                self.remove_allocated(index);
            }
            return Ok(());
        }
        if index < self.allocated_count && range.end == self.allocated[index].start {
            self.allocated[index].start = range.start;
            return Ok(());
        }
        if self.allocated_count == MAX_RANGES {
            return Err(Error::RangeCapacity);
        }
        for current in (index..self.allocated_count).rev() {
            self.allocated[current + 1] = self.allocated[current];
        }
        self.allocated[index] = range;
        self.allocated_count += 1;
        Ok(())
    }

    fn remove_allocated(&mut self, index: usize) {
        for current in index..self.allocated_count - 1 {
            self.allocated[current] = self.allocated[current + 1];
        }
        self.allocated_count -= 1;
    }

    fn push_free(&mut self, range: Range) -> Result<(), Error> {
        let mut index = 0;
        while index < self.free_count && self.free[index].start < range.start {
            index += 1;
        }
        if (index > 0 && self.free[index - 1].end > range.start)
            || (index < self.free_count && range.end > self.free[index].start)
        {
            return Err(Error::InvalidPage);
        }
        if index > 0 && self.free[index - 1].end == range.start {
            self.free[index - 1].end = range.end;
            if index < self.free_count && self.free[index - 1].end == self.free[index].start {
                self.free[index - 1].end = self.free[index].end;
                self.remove_free(index);
            }
            return Ok(());
        }
        if index < self.free_count && range.end == self.free[index].start {
            self.free[index].start = range.start;
            return Ok(());
        }
        if self.free_count == MAX_RANGES {
            return Err(Error::RangeCapacity);
        }
        for current in (index..self.free_count).rev() {
            self.free[current + 1] = self.free[current];
        }
        self.free[index] = range;
        self.free_count += 1;
        Ok(())
    }

    fn remove_free(&mut self, index: usize) {
        for current in index..self.free_count - 1 {
            self.free[current] = self.free[current + 1];
        }
        self.free_count -= 1;
    }
}

#[cfg(feature = "test-allocator")]
pub fn self_test() -> Result<(), u8> {
    // SAFETY: this fixture is called once by the boot CPU before interrupts
    // are enabled and uses storage separate from the production allocator.
    let allocator = unsafe { &mut *core::ptr::addr_of_mut!(TEST_ALLOCATOR) };

    // Unaligned usable extents are rounded inward, never outward.
    if allocator
        .initialize(&[region(0x1003, 0x2fff, MemoryType::Usable)])
        .is_err()
        || allocator.free_bytes() != 2 * PAGE_SIZE
        || allocator.allocate_page(0x4000) != Some(0x2000)
        || allocator.allocate_page(0x4000) != Some(0x3000)
        || allocator.allocate_page(0x4000).is_some()
    {
        return Err(1);
    }

    // Reject arithmetic overflow and overlapping allocatable/reclaimable maps.
    if allocator.initialize(&[region(u64::MAX - 0x7ff, PAGE_SIZE, MemoryType::Usable)])
        != Err(Error::InvalidPage)
    {
        return Err(2);
    }
    if allocator.initialize(&[
        region(0x1000, 3 * PAGE_SIZE, MemoryType::Usable),
        region(0x2000, PAGE_SIZE, MemoryType::LoaderReclaimable),
    ]) != Err(Error::InvalidPage)
    {
        return Err(3);
    }
    if allocator.initialize(&[
        region(0x1000, 3 * PAGE_SIZE, MemoryType::Usable),
        region(0x2000, PAGE_SIZE, MemoryType::Reserved),
    ]) != Err(Error::InvalidPage)
    {
        return Err(14);
    }
    if allocator.initialize(&[
        region(0x3000, PAGE_SIZE, MemoryType::Usable),
        region(0x1000, PAGE_SIZE, MemoryType::Reserved),
    ]) != Err(Error::InvalidPage)
    {
        return Err(15);
    }

    // Exhaustion, upper-address bound, unaligned/foreign/double frees, and
    // splitting/rejoining an allocated run are all covered on the real code.
    if allocator
        .initialize(&[region(0x1000, 3 * PAGE_SIZE, MemoryType::Usable)])
        .is_err()
    {
        return Err(4);
    }
    let Some(first) = allocator.allocate_page(0x2000) else {
        return Err(5);
    };
    if first != 0x1000
        || allocator.allocate_page(0x2000).is_some()
        || allocator.free_page(first + 1) != Err(Error::InvalidPage)
        || allocator.free_page(0x9000) != Err(Error::InvalidPage)
        || allocator.free_page(first).is_err()
        || allocator.free_page(first) != Err(Error::InvalidPage)
    {
        return Err(6);
    }
    if allocator
        .initialize(&[region(0x1000, 3 * PAGE_SIZE, MemoryType::Usable)])
        .is_err()
    {
        return Err(7);
    }
    let (Some(a), Some(b), Some(c)) = (
        allocator.allocate_page(0x4000),
        allocator.allocate_page(0x4000),
        allocator.allocate_page(0x4000),
    ) else {
        return Err(8);
    };
    if [a, b, c] != [0x1000, 0x2000, 0x3000]
        || allocator.free_page(b).is_err()
        || allocator.allocated_bytes() != 2 * PAGE_SIZE
        || allocator.free_bytes() != PAGE_SIZE
        || allocator.allocate_page(0x4000) != Some(b)
    {
        return Err(9);
    }

    // Firmware-reserved memory never enters the free list. Boot metadata and
    // loader-only pages remain unavailable until the explicit post-teardown
    // reclamation call.
    if allocator
        .initialize(&[
            region(0x1000, 2 * PAGE_SIZE, MemoryType::Usable),
            region(0x5000, PAGE_SIZE, MemoryType::BootInfo),
            region(0x7000, 2 * PAGE_SIZE, MemoryType::LoaderReclaimable),
            region(0x9000, 2 * PAGE_SIZE, MemoryType::Reserved),
            region(0xb000, PAGE_SIZE, MemoryType::KernelImage),
            region(0xc000, PAGE_SIZE, MemoryType::KernelStack),
            region(0xd000, PAGE_SIZE, MemoryType::Framebuffer),
            region(0xe000, PAGE_SIZE, MemoryType::AcpiNvs),
            region(0xf000, PAGE_SIZE, MemoryType::AcpiReclaimable),
            region(0x10000, PAGE_SIZE, MemoryType::BadMemory),
        ])
        .is_err()
        || allocator.free_bytes() != 2 * PAGE_SIZE
        || allocator.reclaim_boot_memory() != Ok(3 * PAGE_SIZE)
        || allocator.free_bytes() != 5 * PAGE_SIZE
    {
        return Err(10);
    }
    for expected in [0x1000, 0x2000, 0x5000, 0x7000, 0x8000] {
        if allocator.allocate_page(u64::MAX) != Some(expected) {
            return Err(11);
        }
    }
    if allocator.free_bytes() != 0 {
        return Err(20);
    }
    if allocator.allocate_page(u64::MAX).is_some() {
        return Err(21);
    }

    // Clip at the architecture's physical address limit (4 GiB on i686).
    if allocator
        .initialize(&[region(
            PHYSICAL_LIMIT - PAGE_SIZE,
            2 * PAGE_SIZE,
            MemoryType::Usable,
        )])
        .is_err()
        || allocator.allocate_page(PHYSICAL_LIMIT - 1).is_some()
        || allocator.allocate_page(PHYSICAL_LIMIT) != Some(PHYSICAL_LIMIT - PAGE_SIZE)
        || allocator.allocate_page(PHYSICAL_LIMIT).is_some()
    {
        return Err(13);
    }

    // A fragmented map larger than the fixed range table must fail cleanly.
    let mut fragmented = [MemoryRegion::default(); MAX_RANGES + 1];
    for (index, item) in fragmented.iter_mut().enumerate() {
        *item = region(
            (index as u64 * 2 + 1) * PAGE_SIZE,
            PAGE_SIZE,
            MemoryType::Usable,
        );
    }
    if allocator.initialize(&fragmented) == Err(Error::RangeCapacity) {
        Ok(())
    } else {
        Err(16)
    }
}

#[cfg(feature = "test-allocator")]
fn region(base: u64, length: u64, kind: MemoryType) -> MemoryRegion {
    MemoryRegion {
        physical_base: base,
        length,
        kind: kind as u32,
        attributes: 0,
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod property_tests {
    use super::*;
    use alloc::{vec, vec::Vec};

    fn usable(base: u64, pages: u64) -> MemoryRegion {
        MemoryRegion { physical_base: base, length: pages * PAGE_SIZE,
            kind: MemoryType::Usable as u32, attributes: 0 }
    }

    #[test]
    fn randomized_allocation_matches_page_ownership() {
        for bitmap in [false, true] {
            let mut allocator = PageAllocator::new();
            allocator.initialize(&[usable(0x1000, 128), usable(0x20_0000, 128)]).unwrap();
            let mut words = vec![u64::MAX; 4];
            if bitmap {
                let mut map = Bitmap { words: words.as_mut_ptr(), pages: 256, free: 256, hint: 0 };
                for index in 0..256 { map.mark(index, false); }
                allocator.bitmap = Some(map);
            }
            let pages: Vec<u64> = (0..128).map(|i| 0x1000 + i * PAGE_SIZE)
                .chain((0..128).map(|i| 0x20_0000 + i * PAGE_SIZE)).collect();
            let mut owned = [false; 256];
            let mut seed = 0x4712_9fab_3377_42d1u64;
            for _ in 0..25_000 {
                seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
                let index = (seed as usize >> 8) % pages.len();
                if seed & 1 == 0 && owned[index] {
                    assert_eq!(allocator.free_page(pages[index]), Ok(()));
                    owned[index] = false;
                    assert_eq!(allocator.free_page(pages[index]), Err(Error::InvalidPage));
                } else {
                    let limit = if seed & 2 == 0 { 0x10_0000 } else { u64::MAX };
                    let expected = pages.iter().enumerate().any(|(i, &p)| !owned[i] && p + PAGE_SIZE <= limit);
                    let result = allocator.allocate_page(limit);
                    assert_eq!(result.is_some(), expected);
                    if let Some(page) = result {
                        let i = pages.iter().position(|&p| p == page).unwrap();
                        assert!(!owned[i] && page + PAGE_SIZE <= limit);
                        owned[i] = true;
                    }
                }
                let used = owned.iter().filter(|&&value| value).count() as u64 * PAGE_SIZE;
                assert_eq!(allocator.allocated_bytes(), used);
                assert_eq!(allocator.free_bytes(), 256 * PAGE_SIZE - used);
                assert_eq!(allocator.free_page(0x123), Err(Error::InvalidPage));
            }
            drop(allocator);
            drop(words);
        }
    }
}
