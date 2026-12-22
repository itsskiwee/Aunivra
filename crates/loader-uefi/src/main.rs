#![no_main]
#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use aunivra_boot_protocol::{
    BootInfo, FramebufferFormat, MemoryRegion, MemoryType as AunivraMemoryType,
};
use aunivra_x86_io::{serial_byte, serial_init};
use core::{mem::size_of, ptr::NonNull};
use uefi::prelude::*;
use uefi::proto::console::gop::{GraphicsOutput, PixelFormat};
use uefi::proto::media::file::{File, FileAttribute, FileInfo, FileMode};
use uefi::{cstr16, mem::memory_map::MemoryMap};

#[cfg(feature = "verified-boot")]
mod verified_boot;

const PAGE_SIZE: u64 = 4096;
const KERNEL_PHYSICAL_LIMIT: u64 = 0x0400_0000;
const MAX_KERNEL_IMAGE_BYTES: u64 = 0x0010_0000;
const MAX_USER_IMAGE_BYTES: usize = 64 * 1024;
const BOOT_MAP_PAGES: usize = 8;
const BOOT_MAP_CAPACITY: usize = BOOT_MAP_PAGES * 4096 / size_of::<MemoryRegion>();
const KERNEL_STACK_TOP: u64 = 0xffff_ffff_8000_0000;
const KERNEL_STACK_PAGES: usize = 8;
const FRAMEBUFFER_VIRTUAL_BASE: u64 = 0xffff_ffff_c000_0000;
const MAX_TRACKED_ALLOCATIONS: usize = 128;

static mut TRACKED_ALLOCATIONS: [Option<(u64, usize)>; MAX_TRACKED_ALLOCATIONS] =
    [None; MAX_TRACKED_ALLOCATIONS];
static mut TRACKED_ALLOCATION_COUNT: usize = 0;
static mut ORIGINAL_GOP_MODE: Option<(usize, usize, usize, PixelFormat)> = None;
static mut GOP_MODE_CHANGED: bool = false;

#[derive(Clone, Copy)]
struct FramebufferInfo {
    physical_base: u64,
    virtual_base: u64,
    size: u64,
    width: u32,
    height: u32,
    pitch: u32,
    format: u32,
}

fn configure_framebuffer() -> Option<FramebufferInfo> {
    let handles = uefi::boot::find_handles::<GraphicsOutput>().ok()?;
    for handle in handles {
        let Ok(mut gop) = uefi::boot::open_protocol_exclusive::<GraphicsOutput>(handle) else {
            continue;
        };
        let original = gop.current_mode_info();
        // Save the first console mode for use if boot exits before handoff.
        unsafe {
            if core::ptr::addr_of!(ORIGINAL_GOP_MODE).read().is_none() {
                core::ptr::addr_of_mut!(ORIGINAL_GOP_MODE).write(Some((
                    original.resolution().0,
                    original.resolution().1,
                    original.stride(),
                    original.pixel_format(),
                )));
            }
        }
        let mut best = None;
        let mut best_score = u64::MAX;
        for mode in gop.modes() {
            let info = mode.info();
            let (width, height) = info.resolution();
            let format = match info.pixel_format() {
                PixelFormat::Rgb => FramebufferFormat::Rgbx8888,
                PixelFormat::Bgr => FramebufferFormat::Bgrx8888,
                _ => continue,
            };
            if width < 640 || height < 400 || width > 8192 || height > 8192 {
                continue;
            }
            let Some(pitch) = info.stride().checked_mul(4) else {
                continue;
            };
            let Some(byte_len) = pitch.checked_mul(height) else {
                continue;
            };
            let distance =
                (width.abs_diff(1024) as u64) * 768 + (height.abs_diff(768) as u64) * 1024;
            if distance < best_score {
                best = Some((mode, width, height, pitch, byte_len, format));
                best_score = distance;
            }
        }
        let Some((mode, width, height, pitch, required_size, format)) = best else {
            continue;
        };
        if gop.set_mode(&mode).is_err() {
            continue;
        }
        unsafe { core::ptr::addr_of_mut!(GOP_MODE_CHANGED).write(true) };
        let info = gop.current_mode_info();
        let (actual_width, actual_height) = info.resolution();
        let actual_pitch = match info.stride().checked_mul(4) {
            Some(value) => value,
            None => continue,
        };
        if actual_width != width || actual_height != height || actual_pitch != pitch {
            continue;
        }
        let mut framebuffer = gop.frame_buffer();
        let physical_base = framebuffer.as_mut_ptr() as u64;
        let reported_size = framebuffer.size() as u64;
        if reported_size < required_size as u64 {
            continue;
        }
        let page_offset = physical_base & (PAGE_SIZE - 1);
        let virtual_base = FRAMEBUFFER_VIRTUAL_BASE + page_offset;
        return Some(FramebufferInfo {
            physical_base,
            virtual_base,
            // Map only the visible scanout bytes. GOP may report a much
            // larger aperture that would overlap the kernel's back buffer.
            size: required_size as u64,
            width: width as u32,
            height: height as u32,
            pitch: pitch as u32,
            format: format as u32,
        });
    }
    None
}

#[entry]
fn main() -> Status {
    if let Err(error) = uefi::helpers::init() {
        return error.status();
    }

    serial_init();
    uefi::println!("AUNIVRA: LOADER_START");
    serial_line("AUNIVRA: LOADER_START");
    // SAFETY: this is the UEFI image entry point and all firmware calls happen
    // before the explicit ExitBootServices transition below.
    unsafe { boot_kernel() }
}

unsafe fn boot_kernel() -> Status {
    use uefi::table::cfg::ConfigTableEntry;

    #[cfg(feature = "verified-boot")]
    if !verified_boot::firmware_enforcing() {
        return loader_error("SECURE_BOOT_REQUIRED", Status::SECURITY_VIOLATION);
    }

    let acpi_rsdp_physical = uefi::system::with_config_table(|tables| {
        [ConfigTableEntry::ACPI2_GUID, ConfigTableEntry::ACPI_GUID]
            .iter()
            .find_map(|guid| {
                tables
                    .iter()
                    .find(|table| table.guid == *guid && !table.address.is_null())
            })
            .map_or(0, |table| table.address as u64)
    });
    let framebuffer = configure_framebuffer();
    if framebuffer.is_some() {
        serial_line("AUNIVRA: GOP_READY");
    } else {
        serial_line("AUNIVRA: GOP_UNAVAILABLE");
    }
    let kernel = match read_kernel() {
        Ok(bytes) => bytes,
        Err((code, status)) => return loader_error(code, status),
    };
    #[cfg(feature = "verified-boot")]
    if !verified_boot::kernel_matches(&kernel) {
        return loader_error("KERNEL_AUTHENTICATION_FAILED", Status::SECURITY_VIOLATION);
    }
    #[cfg(feature = "verified-boot")]
    serial_line("AUNIVRA: KERNEL_AUTHENTICATED");
    uefi::println!("AUNIVRA: KERNEL_FILE_OK");
    let user_image = match read_user_init() {
        Ok(image) => image,
        Err((code, status)) => return loader_error(code, status),
    };

    let (entry, mut segments) = match parse_elf(&kernel) {
        Ok(parsed) => parsed,
        Err(error) => return loader_error(error.code(), Status::LOAD_ERROR),
    };
    let nx_enabled = enable_nx();
    let mut physical_start = segments
        .iter()
        .map(|segment| segment.physical_address)
        .min()
        .unwrap()
        & !(PAGE_SIZE - 1);
    let virtual_start = segments
        .iter()
        .map(|segment| segment.virtual_address)
        .min()
        .unwrap()
        & !(PAGE_SIZE - 1);
    let physical_end = match segments
        .iter()
        .map(|segment| segment.physical_address.checked_add(segment.memory_size))
        .try_fold(0u64, |current, end| end.map(|end| current.max(end)))
    {
        Some(end) => end
            .checked_add(PAGE_SIZE - 1)
            .map(|end| end & !(PAGE_SIZE - 1)),
        None => None,
    };
    let Some(mut physical_end) = physical_end else {
        return loader_error("ELF_RANGE", Status::LOAD_ERROR);
    };
    if physical_end - physical_start > MAX_KERNEL_IMAGE_BYTES {
        return loader_error("KERNEL_TOO_LARGE", Status::LOAD_ERROR);
    }
    let image_pages = ((physical_end - physical_start) / PAGE_SIZE) as usize;
    let requested_image = uefi::boot::allocate_pages(
        uefi::boot::AllocateType::Address(physical_start),
        uefi::boot::MemoryType::LOADER_DATA,
        image_pages,
    );
    let image_memory = match requested_image {
        Ok(address) => address,
        Err(_) => match uefi::boot::allocate_pages(
            uefi::boot::AllocateType::MaxAddress(KERNEL_PHYSICAL_LIMIT - 1),
            uefi::boot::MemoryType::LOADER_DATA,
            image_pages,
        ) {
            Ok(address) => {
                let relocated_start = address.as_ptr() as u64;
                let offset = relocated_start as i128 - physical_start as i128;
                for segment in &mut segments {
                    segment.physical_address = (segment.physical_address as i128 + offset) as u64;
                }
                let relocated_end = relocated_start + (physical_end - physical_start);
                // The kernel uses the physical bounds for handoff accounting.
                physical_end = relocated_end;
                physical_start = relocated_start;
                address
            }
            Err(error) => return loader_error("KERNEL_ALLOC", error.status()),
        },
    };
    if !track_allocation(image_memory.as_ptr() as u64, image_pages) {
        return loader_error("ALLOCATION_TRACKER_FULL", Status::OUT_OF_RESOURCES);
    }
    // SAFETY: UEFI allocated this physical range and every segment bound was
    // validated by parse_elf. ELF memory tails are zero initialized here.
    unsafe {
        core::ptr::write_bytes(image_memory.as_ptr(), 0, image_pages * PAGE_SIZE as usize);
        for segment in &segments {
            core::ptr::copy_nonoverlapping(
                kernel.as_ptr().add(segment.file_offset),
                segment.physical_address as *mut u8,
                segment.file_size,
            );
        }
    }

    let stack = match uefi::boot::allocate_pages(
        uefi::boot::AllocateType::MaxAddress(0xffff_ffff),
        uefi::boot::MemoryType::LOADER_DATA,
        KERNEL_STACK_PAGES + 1,
    ) {
        Ok(stack) => {
            let base = stack.as_ptr() as u64;
            // The first page is the unmapped stack guard; return it to the
            // firmware allocator before the final memory map is captured.
            if let Err(error) = unsafe { uefi::boot::free_pages(stack, 1) } {
                return loader_error("STACK_GUARD_FREE", error.status());
            }
            if !track_allocation(base + PAGE_SIZE, KERNEL_STACK_PAGES) {
                return loader_error("ALLOCATION_TRACKER_FULL", Status::OUT_OF_RESOURCES);
            }
            base
        }
        Err(error) => return loader_error("STACK_ALLOC", error.status()),
    };
    let (user_image_physical, user_image_size) = if let Some(bytes) = user_image.as_ref() {
        if bytes.is_empty() || bytes.len() > MAX_USER_IMAGE_BYTES {
            return loader_error("USER_IMAGE_SIZE", Status::LOAD_ERROR);
        }
        let pages = bytes.len().div_ceil(PAGE_SIZE as usize);
        let memory = match uefi::boot::allocate_pages(
            uefi::boot::AllocateType::MaxAddress(0xffff_ffff),
            uefi::boot::MemoryType::LOADER_DATA,
            pages,
        ) {
            Ok(memory) => memory,
            Err(error) => return loader_error("USER_IMAGE_ALLOC", error.status()),
        };
        if !track_allocation(memory.as_ptr() as u64, pages) {
            return loader_error("ALLOCATION_TRACKER_FULL", Status::OUT_OF_RESOURCES);
        }
        // The padded pages are boot metadata, inaccessible to ring 3, and are
        // returned to the allocator after the kernel drops the identity map.
        unsafe {
            core::ptr::write_bytes(memory.as_ptr(), 0, pages * PAGE_SIZE as usize);
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), memory.as_ptr(), bytes.len());
        }
        (memory.as_ptr() as u64, bytes.len() as u64)
    } else {
        (0, 0)
    };
    let boot_page = match uefi::boot::allocate_pages(
        uefi::boot::AllocateType::MaxAddress(0xffff_ffff),
        uefi::boot::MemoryType::LOADER_DATA,
        1,
    ) {
        Ok(page) => page,
        Err(error) => return loader_error("BOOTINFO_ALLOC", error.status()),
    };
    if !track_allocation(boot_page.as_ptr() as u64, 1) {
        return loader_error("ALLOCATION_TRACKER_FULL", Status::OUT_OF_RESOURCES);
    }
    let map_page = match uefi::boot::allocate_pages(
        uefi::boot::AllocateType::MaxAddress(0xffff_ffff),
        uefi::boot::MemoryType::LOADER_DATA,
        BOOT_MAP_PAGES,
    ) {
        Ok(page) => page,
        Err(error) => return loader_error("MMAP_ALLOC", error.status()),
    };
    if !track_allocation(map_page.as_ptr() as u64, BOOT_MAP_PAGES) {
        return loader_error("ALLOCATION_TRACKER_FULL", Status::OUT_OF_RESOURCES);
    }
    // SAFETY: both page ranges were allocated above and are writable.
    unsafe {
        core::ptr::write_bytes(boot_page.as_ptr(), 0, PAGE_SIZE as usize);
        core::ptr::write_bytes(map_page.as_ptr(), 0, BOOT_MAP_PAGES * PAGE_SIZE as usize);
    }

    let mut page_table_bytes = 0;
    let (root, root_physical) = match create_page_tables(
        &segments,
        physical_start,
        physical_end,
        stack,
        framebuffer,
        nx_enabled,
        &mut page_table_bytes,
    ) {
        Ok(root) => root,
        Err(status) => return loader_error("PAGING_ALLOC", status),
    };

    // UEFI 2.10 x64 boot services run with identity mappings. The
    // transition routine is aligned and fits wholly in one page. If it is
    // above the bootstrap aperture, identity-map that page alone.
    let transition = (enter_kernel as *const () as u64) & !(PAGE_SIZE - 1);
    if transition >= 1 << 32 {
        if transition >= 1 << 47 {
            return loader_error("PAGING_TRANSITION_ADDRESS", Status::UNSUPPORTED);
        }
        if let Err(status) = map_pages(root, transition, transition, 1, 1, &mut page_table_bytes) {
            return loader_error("PAGING_ALLOC", status);
        }
    }

    // All dynamic ELF/file buffers are no longer needed. The post-exit path
    // uses only the fixed boot structures, descriptors, and stack.
    drop(kernel);
    drop(user_image);
    drop(segments);
    // The chosen mode is now part of the successful handoff.
    unsafe { core::ptr::addr_of_mut!(GOP_MODE_CHANGED).write(false) };
    uefi::println!("AUNIVRA: EXIT_BOOT_SERVICES");
    // SAFETY: this helper retries a stale map key and returns the final map.
    let memory_map = unsafe { uefi::boot::exit_boot_services(None) };

    // SAFETY: the page allocation was zeroed, is aligned, and is exclusively
    // owned by the loader until handoff. All-zero MemoryRegion is valid.
    let regions = unsafe {
        core::slice::from_raw_parts_mut(map_page.cast::<MemoryRegion>().as_ptr(), BOOT_MAP_CAPACITY)
    };
    let mut count = 0;
    for descriptor in memory_map.entries() {
        let Some(length) = descriptor.page_count.checked_mul(PAGE_SIZE) else {
            map_error("MMAP_RANGE");
        };
        if length == 0 || descriptor.phys_start.checked_add(length).is_none() {
            map_error("MMAP_RANGE");
        }
        let Some(slot) = regions.get_mut(count) else {
            map_error("MMAP_TOO_LARGE");
        };
        *slot = MemoryRegion {
            physical_base: descriptor.phys_start,
            length,
            kind: map_memory_type(descriptor.ty) as u32,
            attributes: descriptor.att.bits() as u32,
        };
        count += 1;
    }
    regions[..count].sort_unstable_by_key(|region| region.physical_base);
    for pair in regions[..count].windows(2) {
        if pair[0].physical_base + pair[0].length > pair[1].physical_base {
            map_error("MMAP_OVERLAP");
        }
    }
    count = coalesce_regions(&mut regions[..count]);

    // Page-table pages reachable through retained mappings stay reserved;
    // the lower identity tree is intentionally omitted and becomes reclaimable
    // when the kernel clears PML4[0].
    mark_active_page_tables(regions, &mut count, root);

    use AunivraMemoryType as Kind;
    for (base, length, kind) in [
        (0, 0x10_0000, Kind::Reserved),
        (
            physical_start,
            physical_end - physical_start,
            Kind::KernelImage,
        ),
        (
            stack + PAGE_SIZE,
            KERNEL_STACK_PAGES as u64 * PAGE_SIZE,
            Kind::KernelStack,
        ),
        (boot_page.as_ptr() as u64, PAGE_SIZE, Kind::BootInfo),
        (
            map_page.as_ptr() as u64,
            BOOT_MAP_PAGES as u64 * PAGE_SIZE,
            Kind::BootInfo,
        ),
    ] {
        count = override_region(regions, count, base, length, kind);
    }
    if user_image_size != 0 {
        count = override_region(
            regions,
            count,
            user_image_physical,
            user_image_size.div_ceil(PAGE_SIZE) * PAGE_SIZE,
            Kind::BootInfo,
        );
    }
    if let Some(framebuffer) = framebuffer {
        count = override_region(
            regions,
            count,
            framebuffer.physical_base,
            framebuffer.size,
            Kind::Framebuffer,
        );
    }
    count = coalesce_regions(&mut regions[..count]);

    // SAFETY: the preallocated map buffer can hold all descriptors and is
    // identity mapped by the bootstrap map. The boot-info page is one page.
    unsafe {
        boot_page.cast::<BootInfo>().write(BootInfo {
            memory_map_physical: map_page.as_ptr() as u64,
            memory_map_count: count as u64,
            acpi_rsdp_physical,
            kernel_physical_base: physical_start,
            kernel_virtual_base: virtual_start,
            kernel_size: physical_end - physical_start,
            stack_virtual_base: KERNEL_STACK_TOP - KERNEL_STACK_PAGES as u64 * PAGE_SIZE,
            stack_size: KERNEL_STACK_PAGES as u64 * PAGE_SIZE,
            page_table_root_physical: root_physical,
            framebuffer_physical: framebuffer.map_or(0, |fb| fb.physical_base),
            framebuffer_size: framebuffer.map_or(0, |fb| fb.size),
            framebuffer_width: framebuffer.map_or(0, |fb| fb.width),
            framebuffer_height: framebuffer.map_or(0, |fb| fb.height),
            framebuffer_pitch: framebuffer.map_or(0, |fb| fb.pitch),
            framebuffer_format: framebuffer.map_or(0, |fb| fb.format),
            framebuffer_virtual_base: framebuffer.map_or(0, |fb| fb.virtual_base),
            page_table_bytes,
            boot_info_bytes: PAGE_SIZE,
            memory_map_bytes: BOOT_MAP_PAGES as u64 * PAGE_SIZE,
            user_image_physical,
            user_image_size,
            ..BootInfo::new()
        });
    }

    serial_line("AUNIVRA: MMAP_READY");
    // SAFETY: after CR3 the routine fetches on its identity-mapped text
    // page and uses only registers and the retained kernel stack.
    unsafe {
        enter_kernel(
            root_physical,
            entry,
            boot_page.as_ptr() as u64,
            KERNEL_STACK_TOP,
        )
    }
}

#[derive(Clone, Copy)]
struct Segment {
    virtual_address: u64,
    physical_address: u64,
    file_offset: usize,
    file_size: usize,
    memory_size: u64,
    flags: u32,
}

fn parse_elf(bytes: &[u8]) -> Result<(u64, Vec<Segment>), ElfError> {
    if bytes.len() < 64 {
        return Err(ElfError::Truncated);
    }
    if &bytes[..4] != b"\x7fELF" {
        return Err(ElfError::BadMagic);
    }
    if bytes[4] != 2 {
        return Err(ElfError::WrongClass);
    }
    if bytes[5] != 1 || bytes[6] != 1 || u32_at(bytes, 20).ok_or(ElfError::Truncated)? != 1 {
        return Err(ElfError::UnsupportedFormat);
    }
    if u16_at(bytes, 16).ok_or(ElfError::Truncated)? != 2 {
        return Err(ElfError::NotExecutable);
    }
    if u16_at(bytes, 18).ok_or(ElfError::Truncated)? != 62 {
        return Err(ElfError::WrongMachine);
    }
    if u16_at(bytes, 52).ok_or(ElfError::Truncated)? != 64 {
        return Err(ElfError::Truncated);
    }
    let entry = u64_at(bytes, 24).ok_or(ElfError::Truncated)?;
    let phoff = usize::try_from(u64_at(bytes, 32).ok_or(ElfError::Truncated)?)
        .map_err(|_| ElfError::Truncated)?;
    let phentsize = u16_at(bytes, 54).ok_or(ElfError::Truncated)? as usize;
    let phnum = u16_at(bytes, 56).ok_or(ElfError::Truncated)? as usize;
    if phoff < 64 || phentsize != 56 || phnum == 0 || phnum > 128 {
        return Err(ElfError::NoLoadableSegments);
    }
    let table_end = phoff
        .checked_add(phentsize.checked_mul(phnum).ok_or(ElfError::Truncated)?)
        .ok_or(ElfError::Truncated)?;
    if table_end > bytes.len() {
        return Err(ElfError::Truncated);
    }

    let mut segments = Vec::new();
    let mut entry_found = false;
    for i in 0..phnum {
        let at = phoff
            .checked_add(i.checked_mul(phentsize).ok_or(ElfError::Truncated)?)
            .ok_or(ElfError::Truncated)?;
        let segment_type = u32_at(bytes, at).ok_or(ElfError::Truncated)?;
        if matches!(segment_type, 2 | 3 | 7) {
            return Err(ElfError::UnsupportedFormat);
        }
        if segment_type != 1 {
            continue;
        }
        let flags = u32_at(bytes, at + 4).ok_or(ElfError::Truncated)?;
        let file_offset = usize::try_from(u64_at(bytes, at + 8).ok_or(ElfError::Truncated)?)
            .map_err(|_| ElfError::Truncated)?;
        let virtual_address = u64_at(bytes, at + 16).ok_or(ElfError::Truncated)?;
        let physical_address = u64_at(bytes, at + 24).ok_or(ElfError::Truncated)?;
        let file_size = usize::try_from(u64_at(bytes, at + 32).ok_or(ElfError::Truncated)?)
            .map_err(|_| ElfError::Truncated)?;
        let memory_size = u64_at(bytes, at + 40).ok_or(ElfError::Truncated)?;
        let alignment = u64_at(bytes, at + 48).ok_or(ElfError::Truncated)?;
        let file_end = file_offset
            .checked_add(file_size)
            .ok_or(ElfError::Truncated)?;
        let memory_end = virtual_address
            .checked_add(memory_size)
            .ok_or(ElfError::SegmentRange)?;
        let physical_end = physical_address
            .checked_add(memory_size)
            .ok_or(ElfError::SegmentRange)?;
        if file_end > bytes.len() {
            return Err(ElfError::Truncated);
        }
        if memory_size < file_size as u64
            || memory_size == 0
            || flags & !7 != 0
            || flags & 3 == 3
            || virtual_address % PAGE_SIZE != physical_address % PAGE_SIZE
            || alignment > 1
                && (!alignment.is_power_of_two()
                    || virtual_address % alignment != file_offset as u64 % alignment)
            || physical_address < 0x20_0000
            || physical_end > KERNEL_PHYSICAL_LIMIT
            || !is_kernel_virtual(virtual_address)
            || !is_kernel_virtual(memory_end - 1)
        {
            return Err(ElfError::SegmentRange);
        }
        if entry >= virtual_address && entry < memory_end && flags & 1 != 0 {
            entry_found = true;
        }
        for other in &segments {
            let other: &Segment = other;
            let virtual_page_start = virtual_address & !(PAGE_SIZE - 1);
            let virtual_page_end = memory_end
                .checked_add(PAGE_SIZE - 1)
                .ok_or(ElfError::SegmentRange)?
                & !(PAGE_SIZE - 1);
            let other_virtual_start = other.virtual_address & !(PAGE_SIZE - 1);
            let other_virtual_end = other
                .virtual_address
                .checked_add(other.memory_size)
                .and_then(|end| end.checked_add(PAGE_SIZE - 1))
                .ok_or(ElfError::SegmentRange)?
                & !(PAGE_SIZE - 1);
            let physical_page_start = physical_address & !(PAGE_SIZE - 1);
            let physical_page_end = physical_end
                .checked_add(PAGE_SIZE - 1)
                .ok_or(ElfError::SegmentRange)?
                & !(PAGE_SIZE - 1);
            let other_physical_start = other.physical_address & !(PAGE_SIZE - 1);
            let other_physical_end = other
                .physical_address
                .checked_add(other.memory_size)
                .and_then(|end| end.checked_add(PAGE_SIZE - 1))
                .ok_or(ElfError::SegmentRange)?
                & !(PAGE_SIZE - 1);
            if virtual_page_start < other_virtual_end && other_virtual_start < virtual_page_end
                || physical_page_start < other_physical_end
                    && other_physical_start < physical_page_end
            {
                return Err(ElfError::SegmentOverlap);
            }
        }
        segments.push(Segment {
            virtual_address,
            physical_address,
            file_offset,
            file_size,
            memory_size,
            flags,
        });
    }
    if segments.is_empty() {
        return Err(ElfError::NoLoadableSegments);
    }
    if !entry_found {
        return Err(ElfError::EntryInvalid);
    }
    let physical_start = segments.iter().map(|s| s.physical_address).min().unwrap();
    let physical_end = segments
        .iter()
        .map(|s| s.physical_address + s.memory_size)
        .max()
        .unwrap();
    if physical_end - physical_start > MAX_KERNEL_IMAGE_BYTES {
        return Err(ElfError::TooLarge);
    }
    Ok((entry, segments))
}

#[derive(Clone, Copy)]
enum ElfError {
    Truncated,
    BadMagic,
    WrongClass,
    WrongMachine,
    NotExecutable,
    UnsupportedFormat,
    NoLoadableSegments,
    SegmentRange,
    SegmentOverlap,
    EntryInvalid,
    TooLarge,
}

impl ElfError {
    const fn code(self) -> &'static str {
        match self {
            Self::Truncated => "ELF_TRUNCATED",
            Self::BadMagic => "ELF_BAD_MAGIC",
            Self::WrongClass => "ELF_WRONG_CLASS",
            Self::WrongMachine => "ELF_WRONG_MACHINE",
            Self::NotExecutable => "ELF_WRONG_TYPE",
            Self::UnsupportedFormat => "ELF_UNSUPPORTED_FORMAT",
            Self::NoLoadableSegments => "ELF_NO_LOAD_SEGMENTS",
            Self::SegmentRange => "ELF_SEGMENT_RANGE",
            Self::SegmentOverlap => "ELF_SEGMENT_OVERLAP",
            Self::EntryInvalid => "ELF_BAD_ENTRY",
            Self::TooLarge => "KERNEL_TOO_LARGE",
        }
    }
}

fn is_kernel_virtual(address: u64) -> bool {
    (0xffff_ffff_8000_0000..0xffff_ffff_c000_0000).contains(&address)
}

fn create_page_tables(
    segments: &[Segment],
    image_start: u64,
    image_end: u64,
    stack_physical: u64,
    framebuffer: Option<FramebufferInfo>,
    nx_enabled: bool,
    allocated_bytes: &mut u64,
) -> Result<(NonNull<u64>, u64), Status> {
    let root = alloc_table(allocated_bytes)?;
    let root_physical = root.as_ptr() as u64;
    // Cover the low transition page, boot structures, and page-table root
    // until the kernel has consumed the handoff.
    map_identity_4g(root, allocated_bytes)?;
    exclude_identity_range(root, image_start, image_end, allocated_bytes)?;
    exclude_identity_range(
        root,
        stack_physical + PAGE_SIZE,
        stack_physical + (KERNEL_STACK_PAGES as u64 + 1) * PAGE_SIZE,
        allocated_bytes,
    )?;
    for segment in segments {
        let first_virtual = segment.virtual_address & !(PAGE_SIZE - 1);
        let first_physical = segment.physical_address & !(PAGE_SIZE - 1);
        let offset = segment.virtual_address - first_virtual;
        let span = offset
            .checked_add(segment.memory_size)
            .ok_or(Status::LOAD_ERROR)?;
        let pages =
            (span.checked_add(PAGE_SIZE - 1).ok_or(Status::LOAD_ERROR)? / PAGE_SIZE) as usize;
        let writable = segment.flags & 2 != 0;
        map_pages(
            root,
            first_virtual,
            first_physical,
            pages,
            1 | u64::from(writable) << 1 | (u64::from(nx_enabled && segment.flags & 1 == 0) << 63),
            allocated_bytes,
        )?;
    }
    let stack_virtual = KERNEL_STACK_TOP - KERNEL_STACK_PAGES as u64 * PAGE_SIZE;
    map_pages(
        root,
        stack_virtual,
        stack_physical + PAGE_SIZE,
        KERNEL_STACK_PAGES,
        3 | (u64::from(nx_enabled) << 63),
        allocated_bytes,
    )?;
    if let Some(framebuffer) = framebuffer {
        let physical_page = framebuffer.physical_base & !(PAGE_SIZE - 1);
        let offset = framebuffer.physical_base - physical_page;
        let span = offset
            .checked_add(framebuffer.size)
            .ok_or(Status::LOAD_ERROR)?;
        let pages =
            usize::try_from(span.checked_add(PAGE_SIZE - 1).ok_or(Status::LOAD_ERROR)? / PAGE_SIZE)
                .map_err(|_| Status::LOAD_ERROR)?;
        map_pages(
            root,
            FRAMEBUFFER_VIRTUAL_BASE,
            physical_page,
            pages,
            3 | (u64::from(nx_enabled) << 63),
            allocated_bytes,
        )?;
    }
    // Boot info and map are already covered by the temporary low identity map.
    Ok((root, root_physical))
}

fn map_identity_4g(root: NonNull<u64>, allocated_bytes: &mut u64) -> Result<(), Status> {
    let pdpt = alloc_table(allocated_bytes)?;
    // SAFETY: root is a zeroed, allocated page-table page.
    unsafe { root.as_ptr().write(pdpt.as_ptr() as u64 | 0x3) };
    for pdpt_index in 0..4usize {
        let pd = alloc_table(allocated_bytes)?;
        // SAFETY: pdpt is an allocated, zeroed page-table page.
        unsafe {
            pdpt.as_ptr()
                .add(pdpt_index)
                .write(pd.as_ptr() as u64 | 0x3)
        };
        for index in 0..512usize {
            let physical = ((pdpt_index as u64 * 512 + index as u64) << 21) | 0x83;
            // SAFETY: pd is an allocated, zeroed page directory.
            unsafe { pd.as_ptr().add(index).write(physical) };
        }
    }
    Ok(())
}

fn exclude_identity_range(
    root: NonNull<u64>,
    start: u64,
    end: u64,
    allocated_bytes: &mut u64,
) -> Result<(), Status> {
    let first_chunk = start & !0x1f_ffff;
    let last_chunk = end.saturating_sub(1) & !0x1f_ffff;
    let mut chunk = first_chunk;
    loop {
        let pdpt = child_table(root, 0, allocated_bytes)?;
        let directory = child_table(pdpt, ((chunk >> 30) & 0x1ff) as usize, allocated_bytes)?;
        let pd_index = ((chunk >> 21) & 0x1ff) as usize;
        // SAFETY: directory is the allocated page directory for this address.
        let entry = unsafe { directory.as_ptr().add(pd_index).read() };
        let table = if entry & 0x80 != 0 {
            let table = alloc_table(allocated_bytes)?;
            for index in 0..512usize {
                let physical = chunk + index as u64 * PAGE_SIZE;
                // SAFETY: table is a new, writable page table.
                unsafe { table.as_ptr().add(index).write(physical | 0x3) };
            }
            // SAFETY: directory entry is writable and table is valid.
            unsafe {
                directory
                    .as_ptr()
                    .add(pd_index)
                    .write(table.as_ptr() as u64 | 0x3)
            };
            table
        } else {
            child_table(directory, pd_index, allocated_bytes)?
        };
        let first = ((start.max(chunk) - chunk) / PAGE_SIZE) as usize;
        let limit = ((end.min(chunk + 0x20_0000) - chunk) / PAGE_SIZE) as usize;
        // SAFETY: both endpoints lie in this page table. Existing holes in
        // a previously split large page remain absent.
        unsafe { core::ptr::write_bytes(table.as_ptr().add(first), 0, limit - first) };
        if chunk == last_chunk {
            break;
        }
        chunk = chunk.checked_add(0x20_0000).ok_or(Status::LOAD_ERROR)?;
    }
    Ok(())
}

fn alloc_table(allocated_bytes: &mut u64) -> Result<NonNull<u64>, Status> {
    let page = uefi::boot::allocate_pages(
        uefi::boot::AllocateType::MaxAddress(0xffff_ffff),
        uefi::boot::MemoryType::LOADER_DATA,
        1,
    )
    .map_err(|error| error.status())?;
    if !track_allocation(page.as_ptr() as u64, 1) {
        // SAFETY: this page was just allocated by the loader and has not been
        // published in a page table yet.
        let _ = unsafe { uefi::boot::free_pages(page, 1) };
        return Err(Status::OUT_OF_RESOURCES);
    }
    *allocated_bytes = allocated_bytes
        .checked_add(PAGE_SIZE)
        .ok_or(Status::LOAD_ERROR)?;
    // SAFETY: the newly allocated page is writable and contains 512 entries.
    unsafe { core::ptr::write_bytes(page.as_ptr(), 0, PAGE_SIZE as usize) };
    Ok(page.cast())
}

fn child_table(
    parent: NonNull<u64>,
    index: usize,
    allocated_bytes: &mut u64,
) -> Result<NonNull<u64>, Status> {
    // SAFETY: parent is a page table and index is in 0..512.
    let entry = unsafe { parent.as_ptr().add(index).read() };
    if entry & 1 != 0 {
        return NonNull::new((entry & 0x000f_ffff_ffff_f000) as *mut u64).ok_or(Status::LOAD_ERROR);
    }
    let child = alloc_table(allocated_bytes)?;
    // SAFETY: parent is writable and child is a valid zeroed table page.
    unsafe {
        parent
            .as_ptr()
            .add(index)
            .write(child.as_ptr() as u64 | 0x3)
    };
    Ok(child)
}

fn map_pages(
    root: NonNull<u64>,
    virtual_start: u64,
    physical_start: u64,
    pages: usize,
    flags: u64,
    allocated_bytes: &mut u64,
) -> Result<(), Status> {
    for page in 0..pages {
        let virtual_address = virtual_start + page as u64 * PAGE_SIZE;
        let physical_address = physical_start + page as u64 * PAGE_SIZE;
        let pml4 = ((virtual_address >> 39) & 0x1ff) as usize;
        let pdpt_index = ((virtual_address >> 30) & 0x1ff) as usize;
        let pd_index = ((virtual_address >> 21) & 0x1ff) as usize;
        let pt_index = ((virtual_address >> 12) & 0x1ff) as usize;
        let pdpt = child_table(root, pml4, allocated_bytes)?;
        let pd = child_table(pdpt, pdpt_index, allocated_bytes)?;
        let pt = child_table(pd, pd_index, allocated_bytes)?;
        // SAFETY: leaf table is writable and the physical page was allocated
        // or is a kernel PT_LOAD page after ELF validation.
        unsafe { pt.as_ptr().add(pt_index).write(physical_address | flags) };
    }
    Ok(())
}

fn enable_nx() -> bool {
    // SAFETY: CPUID guards access to EFER.NXE before reading or writing the MSR.
    unsafe {
        let max = core::arch::x86_64::__cpuid(0x8000_0000).eax;
        if max < 0x8000_0001 || core::arch::x86_64::__cpuid(0x8000_0001).edx & (1 << 20) == 0 {
            return false;
        }
        let low: u32;
        let high: u32;
        core::arch::asm!(
            "rdmsr",
            in("ecx") 0xc000_0080u32,
            out("eax") low,
            out("edx") high,
            options(nomem, nostack)
        );
        let efer = (((high as u64) << 32) | low as u64) | (1 << 11);
        core::arch::asm!(
            "wrmsr",
            in("ecx") 0xc000_0080u32,
            in("eax") efer as u32,
            in("edx") (efer >> 32) as u32,
            options(nomem, nostack)
        );
        true
    }
}

fn map_memory_type(kind: uefi::boot::MemoryType) -> AunivraMemoryType {
    use uefi::boot::MemoryType as U;
    if kind == U::CONVENTIONAL {
        AunivraMemoryType::Usable
    } else if kind == U::ACPI_RECLAIM {
        AunivraMemoryType::AcpiReclaimable
    } else if kind == U::ACPI_NON_VOLATILE {
        AunivraMemoryType::AcpiNvs
    } else if kind == U::UNUSABLE {
        AunivraMemoryType::BadMemory
    } else if kind == U::LOADER_CODE
        || kind == U::LOADER_DATA
        || kind == U::BOOT_SERVICES_CODE
        || kind == U::BOOT_SERVICES_DATA
    {
        AunivraMemoryType::LoaderReclaimable
    } else {
        // Keep loader data, runtime memory, MMIO, and unknown types reserved.
        AunivraMemoryType::Reserved
    }
}

fn mark_active_page_tables(regions: &mut [MemoryRegion], count: &mut usize, root: NonNull<u64>) {
    *count = override_region(
        regions,
        *count,
        root.as_ptr() as u64,
        PAGE_SIZE,
        AunivraMemoryType::Reserved,
    );
    // Preserve all table pages reachable from high-half mappings. PML4[0]
    // only contains the temporary identity map and is reclaimed at teardown.
    for index in 1..512 {
        // SAFETY: root is a valid zeroed/initialized PML4 page.
        let entry = unsafe { root.as_ptr().add(index).read() };
        if entry & 1 != 0 && entry & 0x80 == 0 {
            mark_table_tree(regions, count, entry & 0x000f_ffff_ffff_f000, 3);
        }
    }
}

fn mark_table_tree(regions: &mut [MemoryRegion], count: &mut usize, physical: u64, level: usize) {
    *count = override_region(
        regions,
        *count,
        physical,
        PAGE_SIZE,
        AunivraMemoryType::Reserved,
    );
    if level == 1 {
        return;
    }
    // SAFETY: each child pointer came from a present non-large page-table entry.
    let entries = unsafe { core::slice::from_raw_parts(physical as *const u64, 512) };
    for &entry in entries {
        if entry & 1 != 0 && !(level <= 3 && entry & 0x80 != 0) {
            mark_table_tree(regions, count, entry & 0x000f_ffff_ffff_f000, level - 1);
        }
    }
}

fn override_region(
    regions: &mut [MemoryRegion],
    mut count: usize,
    base: u64,
    length: u64,
    kind: AunivraMemoryType,
) -> usize {
    let Some(end) = base.checked_add(length) else {
        map_error("MMAP_RANGE");
    };
    let mut index = 0;
    while index < count {
        let current = regions[index];
        let current_end = current.physical_base + current.length;
        if current.physical_base >= end {
            break;
        }
        let overlap_start = current.physical_base.max(base);
        let overlap_end = current_end.min(end);
        if overlap_start >= overlap_end || current.kind == kind as u32 {
            index += 1;
            continue;
        }
        let left = usize::from(current.physical_base < overlap_start);
        let right = usize::from(overlap_end < current_end);
        let growth = left + right;
        if growth > regions.len() - count {
            map_error("MMAP_TOO_LARGE");
        }
        if growth != 0 {
            regions.copy_within(index + 1..count, index + 1 + growth);
            count += growth;
        }
        if left != 0 {
            regions[index].length = overlap_start - current.physical_base;
        }
        regions[index + left] = MemoryRegion {
            physical_base: overlap_start,
            length: overlap_end - overlap_start,
            kind: kind as u32,
            ..current
        };
        if right != 0 {
            regions[index + left + 1] = MemoryRegion {
                physical_base: overlap_end,
                length: current_end - overlap_end,
                ..current
            };
        }
        index += 1 + growth;
    }
    count
}

fn coalesce_regions(regions: &mut [MemoryRegion]) -> usize {
    let mut written = 0;
    for read in 0..regions.len() {
        let current = regions[read];
        if written != 0 {
            let previous = &mut regions[written - 1];
            if previous.physical_base + previous.length == current.physical_base
                && previous.kind == current.kind
                && previous.attributes == current.attributes
            {
                // The contiguous combined range ends at the validated current end.
                previous.length += current.length;
                continue;
            }
        }
        regions[written] = current;
        written += 1;
    }
    written
}

fn map_error(code: &str) -> ! {
    serial_error(code);
    halt()
}

fn read_kernel() -> Result<Vec<u8>, (&'static str, Status)> {
    let io = |error: uefi::Error| ("KERNEL_IO", error.status());
    let mut volume = uefi::boot::get_image_file_system(uefi::boot::image_handle())
        .map_err(|error| ("KERNEL_VOLUME", error.status()))?;
    let mut root = volume.open_volume().map_err(io)?;
    let file = root
        .open(
            cstr16!("\\AUNIVRA\\KERNEL64.ELF"),
            FileMode::Read,
            FileAttribute::empty(),
        )
        .map_err(|error| {
            if error.status() == Status::NOT_FOUND {
                ("KERNEL_MISSING", Status::NOT_FOUND)
            } else {
                io(error)
            }
        })?;
    let mut file = file
        .into_regular_file()
        .ok_or(("KERNEL_IO", Status::LOAD_ERROR))?;
    let size = file.get_boxed_info::<FileInfo>().map_err(io)?.file_size();
    if size > MAX_KERNEL_IMAGE_BYTES {
        return Err(("KERNEL_TOO_LARGE", Status::LOAD_ERROR));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size as usize)
        .map_err(|_| ("KERNEL_IO", Status::OUT_OF_RESOURCES))?;
    bytes.resize(size as usize, 0);
    let mut read = 0;
    while read < bytes.len() {
        let remaining = &mut bytes[read..];
        let count = file.read(remaining).map_err(io)?;
        if count == 0 || count > remaining.len() {
            return Err(("KERNEL_IO", Status::DEVICE_ERROR));
        }
        read += count;
    }
    Ok(bytes)
}

fn read_user_init() -> Result<Option<Vec<u8>>, (&'static str, Status)> {
    let io = |error: uefi::Error| ("USER_IMAGE_IO", error.status());
    let mut volume = uefi::boot::get_image_file_system(uefi::boot::image_handle())
        .map_err(|error| ("USER_IMAGE_VOLUME", error.status()))?;
    let mut root = volume.open_volume().map_err(io)?;
    let file = match root.open(
        cstr16!("\\AUNIVRA\\INIT.ELF"),
        FileMode::Read,
        FileAttribute::empty(),
    ) {
        Ok(file) => file,
        Err(error) if error.status() == Status::NOT_FOUND => return Ok(None),
        Err(error) => return Err(io(error)),
    };
    let mut file = file
        .into_regular_file()
        .ok_or(("USER_IMAGE_NOT_REGULAR", Status::LOAD_ERROR))?;
    let size = file.get_boxed_info::<FileInfo>().map_err(io)?.file_size();
    if size == 0 || size > MAX_USER_IMAGE_BYTES as u64 {
        return Err(("USER_IMAGE_SIZE", Status::LOAD_ERROR));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size as usize)
        .map_err(|_| ("USER_IMAGE_IO", Status::OUT_OF_RESOURCES))?;
    bytes.resize(size as usize, 0);
    let mut read = 0;
    while read < bytes.len() {
        let remaining = &mut bytes[read..];
        let count = file.read(remaining).map_err(io)?;
        if count == 0 || count > remaining.len() {
            return Err(("USER_IMAGE_IO", Status::DEVICE_ERROR));
        }
        read += count;
    }
    Ok(Some(bytes))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn loader_error(code: &str, status: Status) -> Status {
    restore_gop_mode();
    free_tracked_allocations();
    uefi::println!("AUNIVRA: LOADER_ERROR code={} status={:?}", code, status);
    serial_line("AUNIVRA: LOADER_ERROR");
    serial_line(code);
    status
}

fn restore_gop_mode() {
    // SAFETY: only pre-exit loader error paths call this while boot services
    // and the GOP protocol remain available.
    let (changed, original) = unsafe {
        (
            core::ptr::addr_of!(GOP_MODE_CHANGED).read(),
            core::ptr::addr_of!(ORIGINAL_GOP_MODE).read(),
        )
    };
    let Some((width, height, stride, pixel_format)) = original.filter(|_| changed) else {
        return;
    };
    let Ok(handles) = uefi::boot::find_handles::<GraphicsOutput>() else {
        return;
    };
    for handle in handles {
        let Ok(mut gop) = uefi::boot::open_protocol_exclusive::<GraphicsOutput>(handle) else {
            continue;
        };
        if let Some(mode) = gop.modes().find(|mode| {
            mode.info().resolution() == (width, height)
                && mode.info().stride() == stride
                && mode.info().pixel_format() == pixel_format
        }) {
            let _ = gop.set_mode(&mode);
            break;
        }
    }
}

fn track_allocation(base: u64, pages: usize) -> bool {
    // SAFETY: loader allocation tracking runs synchronously before handoff.
    unsafe {
        let count = core::ptr::addr_of_mut!(TRACKED_ALLOCATION_COUNT).read();
        if count == MAX_TRACKED_ALLOCATIONS {
            let _ = uefi::boot::free_pages(NonNull::new_unchecked(base as *mut u8), pages);
            return false;
        }
        core::ptr::addr_of_mut!(TRACKED_ALLOCATIONS)
            .cast::<Option<(u64, usize)>>()
            .add(count)
            .write(Some((base, pages)));
        core::ptr::addr_of_mut!(TRACKED_ALLOCATION_COUNT).write(count + 1);
        true
    }
}

fn free_tracked_allocations() {
    // SAFETY: this is only called on pre-exit error paths. The tracker holds
    // every UEFI page allocation still owned by the loader.
    unsafe {
        let count = core::ptr::addr_of_mut!(TRACKED_ALLOCATION_COUNT).read();
        let allocations =
            core::ptr::addr_of_mut!(TRACKED_ALLOCATIONS).cast::<Option<(u64, usize)>>();
        for index in (0..count).rev() {
            if let Some((base, pages)) = allocations.add(index).read() {
                let _ = uefi::boot::free_pages(NonNull::new_unchecked(base as *mut u8), pages);
                allocations.add(index).write(None);
            }
        }
        core::ptr::addr_of_mut!(TRACKED_ALLOCATION_COUNT).write(0);
    }
}

fn serial_error(code: &str) {
    serial_line("AUNIVRA: LOADER_ERROR");
    serial_line(code);
}

fn serial_line(text: &str) {
    for byte in text.bytes().chain(core::iter::once(b'\n')) {
        serial_byte(byte);
    }
}

fn halt() -> ! {
    loop {
        // SAFETY: halt is the terminal error path with interrupts disabled.
        unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) };
    }
}

unsafe extern "efiapi" {
    fn enter_kernel(cr3: u64, entry: u64, boot_info: u64, stack: u64) -> !;
}

core::arch::global_asm!(
    r#".section .text.transition,"ax""#,
    ".balign 32",
    ".global enter_kernel",
    "enter_kernel:",
    "cli",
    "cld",
    "mov cr3, rcx",
    "mov rsp, r9",
    "and rsp, -16",
    "sub rsp, 8",
    "mov qword ptr [rsp], 0",
    "mov rdi, r8",
    "jmp rdx",
    ".if (. - enter_kernel) > 32",
    ".error \"transition must fit in one aligned block\"",
    ".endif",
);
