#![no_std]
#![no_main]

// Track linker input changes without a host build executable.
#[cfg(target_arch = "x86")]
const _: &str = include_str!("../linker32.ld");
#[cfg(target_arch = "x86_64")]
const _: &str = include_str!("../linker.ld");

use aunivra_boot_protocol::{BootInfo, MemoryRegion, MemoryType, RegionError};
use aunivra_x86_io::{serial_byte, serial_init};
use core::{fmt::Write, panic::PanicInfo};

mod acpi;
mod boot_files;
#[cfg(target_arch = "x86_64")]
mod boot_config;
mod cpu;
#[cfg(target_arch = "x86_64")]
mod descriptors;
mod emergency_stack;
mod firmware_mapping;
pub mod graphics;
mod idt;
mod input;
mod interrupt_controller;
mod keyboard;
mod mouse;
mod page_allocator;
mod paging;
mod pic;
mod shell;
mod storage;
mod timer;
#[cfg(target_arch = "x86_64")]
mod user_process;
#[cfg(target_arch = "x86_64")]
extern crate alloc;
#[cfg(target_arch = "x86_64")]
mod heap;
#[cfg(target_arch = "x86_64")]
mod kernel_protection;
#[cfg(target_arch = "x86_64")]
mod hpet;
#[cfg(target_arch = "x86_64")]
mod net;
#[cfg(all(target_arch = "x86_64", feature = "nvme"))]
mod nvme;
#[cfg(target_arch = "x86_64")]
mod pci;
#[cfg(target_arch = "x86_64")]
mod persist;
#[cfg(target_arch = "x86_64")]
mod process;
#[cfg(target_arch = "x86_64")]
mod process_context;
#[cfg(target_arch = "x86_64")]
mod process_vm;
#[cfg(target_arch = "x86_64")]
mod rtc;
#[cfg(target_arch = "x86_64")]
mod security;
#[cfg(target_arch = "x86_64")]
mod security_audit;
#[cfg(all(target_arch = "x86_64", feature = "verified-boot"))]
mod verified_programs;
#[cfg(target_arch = "x86_64")]
mod startup;
#[cfg(target_arch = "x86_64")]
mod trace;
mod sync;
#[cfg(target_arch = "x86_64")]
mod vfs;
#[cfg(all(target_arch = "x86_64", feature = "virtio-blk"))]
mod virtio_blk;
#[cfg(all(target_arch = "x86_64", feature = "virtio-net"))]
mod virtio_net;
#[cfg(all(target_arch = "x86_64", not(feature = "virtio-net")))]
#[path = "virtio_net_disabled.rs"]
mod virtio_net;

static PAGE_ALLOCATOR: sync::SpinLock<page_allocator::PageAllocator> =
    sync::SpinLock::new(page_allocator::PageAllocator::new());

#[unsafe(no_mangle)]
extern "C" fn _start(boot_info: *const BootInfo) -> ! {
    serial_init();
    serial_line("AUNIVRA: KERNEL_ENTRY");
    idt::install();
    serial_line("AUNIVRA: IDT_READY");
    cpu::report();
    if cfg!(feature = "test-machine-check") {
        // Exercise the fatal vector path without fabricating hardware bank data.
        unsafe { core::arch::asm!("int 0x12", options(nostack)); }
        halt();
    }
    // The loader must place BootInfo in the bootstrap identity mapping.
    let info_address = boot_info as usize as u64;
    let identity_limit = if cfg!(target_arch = "x86_64") { 0x1_0000_0000 } else { 0x0040_0000 };
    if info_address == 0 || info_address % core::mem::align_of::<BootInfo>() as u64 != 0
        || info_address.checked_add(core::mem::size_of::<BootInfo>() as u64)
            .is_none_or(|end| end > identity_limit)
    {
        serial_line("AUNIVRA: BOOT_INFO_INVALID");
        halt();
    }
    // SAFETY: the loader passes a live, initialized BootInfo in that mapping.
    let info = unsafe { &*boot_info };
    if info.valid_header() {
        serial_line("AUNIVRA: BOOT_INFO_OK");
    } else {
        serial_line("AUNIVRA: BOOT_INFO_INVALID");
        halt();
    }
    if cfg!(feature = "test-panic") {
        panic!("deliberate test panic");
    }
    if !report_memory_map(info) {
        halt();
    }
    #[cfg(target_arch = "x86_64")]
    {
        let _ = writeln!(SerialWriter, "AUNIVRA: BOOT_INVENTORY acpi={} framebuffer={} memory_regions={}",
            u8::from(info.acpi_rsdp_physical != 0), u8::from(info.framebuffer_size != 0), info.memory_map_count);
        pci::report_inventory();
    }
    #[cfg(feature = "test-allocator")]
    {
        if let Err(stage) = page_allocator::self_test() {
            serial_write("AUNIVRA: PAGE_ALLOCATOR_TEST_FAILED stage=0x");
            serial_hex(stage as u64);
            serial_write("\n");
            panic!("physical page allocator fixture failed");
        }
        serial_line("AUNIVRA: PAGE_ALLOCATOR_TESTS_OK");
    }
    let memory_map = info.memory_map_physical as *const MemoryRegion;
    // SAFETY: the map was validated and is identity mapped until the kernel
    // removes the low mapping below. The allocator is protected by its lock.
    // SAFETY: report_memory_map validated the map bounds and region ordering.
    let regions =
        unsafe { core::slice::from_raw_parts(memory_map, info.memory_map_count as usize) };
    if PAGE_ALLOCATOR.lock().initialize(regions).is_err() {
        panic!("physical page allocator initialization failed");
    }
    let (free, reclaimable, managed) = {
        let allocator = PAGE_ALLOCATOR.lock();
        (allocator.free_bytes(), allocator.reclaimable_bytes(), allocator.managed_bytes())
    };
    serial_write("AUNIVRA: PAGE_ALLOCATOR_READY usable=0x");
    serial_hex(free);
    serial_write(" reclaimable=0x");
    serial_hex(reclaimable);
    serial_write(" managed=0x");
    serial_hex(managed);
    serial_write("\n");
    let root_physical = info.page_table_root_physical;
    validate_paging_root(root_physical);
    let kernel_bytes = info.kernel_size.div_ceil(4096) * 4096;
    let stack_bytes = info.stack_size;
    let framebuffer_format = info.framebuffer_format;
    let graphics_enabled = graphics::initialize(info, root_physical, &mut *PAGE_ALLOCATOR.lock());
    if graphics_enabled {
        serial_line("AUNIVRA: FRAMEBUFFER_READY");
        if !graphics::pixel_format_self_check() {
            panic!("framebuffer pixel-format self-check failed");
        }
        serial_line("AUNIVRA: GRAPHICS_FORMATS_OK");
        #[cfg(feature = "test-graphics")]
        if !graphics::draw_graphics_fixture() {
            panic!("framebuffer primitive fixture failed");
        }
        #[cfg(feature = "test-graphics")]
        serial_line("AUNIVRA: GRAPHICS_PRIMITIVES_OK");
        serial_write("AUNIVRA: GRAPHICS_MEMORY buffer=0x");
        serial_hex(graphics::back_buffer_bytes());
        serial_write(" pages=0x");
        serial_hex(graphics::back_buffer_bytes() / 4096);
        serial_write(" format=0x");
        serial_hex(framebuffer_format as u64);
        serial_write(" bpp=0x");
        serial_hex(
            (match info.framebuffer_format {
                1 | 2 => 4,
                3 | 4 => 3,
                _ => 0,
            } * 8) as u64,
        );
        serial_write(" allocator_live=0x");
        serial_hex(PAGE_ALLOCATOR.lock().allocated_bytes());
        serial_write("\n");
    } else {
        serial_line("AUNIVRA: FRAMEBUFFER_UNAVAILABLE");
    }
    storage::initialize(root_physical, &mut *PAGE_ALLOCATOR.lock());
    #[cfg(target_arch = "x86_64")]
    let boot_config = boot_config::read();
    #[cfg(target_arch = "x86_64")]
    let user_image = if boot_config.recovery { None } else { boot_files::load_init(info, boot_config.init_path()) };
    #[cfg(all(target_arch = "x86_64", feature = "verified-boot"))]
    if user_image.is_none() {
        serial_line("AUNIVRA: VERIFIED_INIT_REQUIRED");
        halt();
    }
    #[cfg(target_arch = "x86_64")]
    if boot_config.recovery {
        serial_line("AUNIVRA: BOOT_RECOVERY");
    } else if user_image.is_some() {
        serial_line("AUNIVRA: USER_FILE_LOADED");
    } else {
        serial_line("AUNIVRA: USER_FILE_UNAVAILABLE");
        serial_line("AUNIVRA: BOOT_RECOVERY");
    }
    let apic = if info.acpi_rsdp_physical != 0 {
        firmware_mapping::Window::install(root_physical).and_then(|mut window| {
            if let Some((madt, hpet)) = acpi::discover(&mut window, regions, info.acpi_rsdp_physical) {
                let _ = writeln!(SerialWriter, "AUNIVRA: CPU_INVENTORY enabled_processors={} active_processors=1 truncated={}",
                    madt.enabled_processors, u8::from(madt.processors_truncated));
                #[cfg(target_arch = "x86_64")]
                if hpet.is_some_and(|address| hpet::initialize(&mut window, address)) {
                    serial_line("AUNIVRA: HPET_READY");
                }
                #[cfg(target_arch = "x86")]
                let _ = hpet;
                Some((window, madt))
            } else {
                window.remove();
                None
            }
        })
    } else {
        None
    };
    #[cfg(target_arch = "x86_64")]
    if rtc::initialize() { serial_line("AUNIVRA: RTC_READY"); }
    #[cfg(target_arch = "x86_64")]
    if heap::initialize(root_physical).is_err() {
        panic!("kernel heap initialization failed");
    }
    #[cfg(target_arch = "x86_64")]
    virtio_net::initialize(root_physical, &mut *PAGE_ALLOCATOR.lock());
    #[cfg(target_arch = "x86_64")]
    serial_line("AUNIVRA: KERNEL_HEAP_READY");
    // The retained APIC page table is already counted in the kernel image.
    let active_tables = remove_identity_map(root_physical) - u64::from(apic.is_some()) * 4096;
    #[cfg(target_arch = "x86_64")]
    {
        let Some(nx) = kernel_protection::initialize(root_physical) else {
            panic!("kernel page protection initialization failed");
        };
        if cfg!(feature = "verified-boot") && !nx {
            serial_line("AUNIVRA: NX_REQUIRED");
            halt();
        }
        security::initialize();
        security_audit::record(security_audit::Event::Boot, 0, security::features());
        serial_line(if nx { "AUNIVRA: KERNEL_PROTECTION_READY wp=1 nx=1" }
            else { "AUNIVRA: KERNEL_PROTECTION_DEGRADED wp=1 nx=0" });
    }
    let reclaimed = match PAGE_ALLOCATOR.lock().reclaim_boot_memory() {
        Ok(bytes) => bytes,
        Err(_) => panic!("physical page reclamation failed"),
    };
    let Some(page) = PAGE_ALLOCATOR.lock().allocate_page(u64::MAX) else {
        panic!("physical page allocation exhausted");
    };
    if PAGE_ALLOCATOR.lock().free_page(page).is_err() {
        panic!("physical page release failed");
    }
    if PAGE_ALLOCATOR.lock().free_page(page) != Err(page_allocator::Error::InvalidPage) {
        panic!("physical page double-free was accepted");
    }
    serial_write("AUNIVRA: MEMORY_AFTER_TEARDOWN page_tables=0x");
    serial_hex(active_tables);
    serial_write(" image_stack_tables=0x");
    serial_hex(kernel_bytes + stack_bytes + active_tables);
    let graphics_bytes = graphics::back_buffer_bytes();
    serial_write(" graphics_buffer=0x");
    serial_hex(graphics_bytes);
    let storage_bytes = storage::owned_bytes();
    serial_write(" storage_dma=0x");
    serial_hex(storage_bytes);
    #[cfg(target_arch = "x86_64")]
    let network_bytes = virtio_net::owned_bytes();
    #[cfg(not(target_arch = "x86_64"))]
    let network_bytes = 0;
    serial_write(" network_dma=0x");
    serial_hex(network_bytes);
    serial_write(" owned_total=0x");
    serial_hex(kernel_bytes + stack_bytes + active_tables + graphics_bytes + storage_bytes + network_bytes);
    serial_write(" allocator_live=0x");
    serial_hex(PAGE_ALLOCATOR.lock().allocated_bytes());
    serial_write(" reclaimed=0x");
    serial_hex(reclaimed);
    serial_write(" free=0x");
    serial_hex(PAGE_ALLOCATOR.lock().free_bytes());
    serial_write("\n");
    serial_line("AUNIVRA: IDENTITY_MAP_REMOVED");
    #[cfg(target_arch = "x86_64")]
    {
        if page_allocator::enable_bitmap().is_err() {
            panic!("physical allocation bitmap initialization failed");
        }
        serial_line("AUNIVRA: PAGE_BITMAP_READY");
    }
    #[cfg(all(target_arch = "x86_64", feature = "test-kernel-stack"))]
    {
        if cfg!(feature = "test-kernel-stack") {
            let stack = heap::KernelStack::new().expect("test kernel stack allocation failed");
            let bottom = stack.bottom();
            serial_line("AUNIVRA: KERNEL_STACK_GUARD_TEST");
            // SAFETY: the test deliberately pushes below the allocated stack into
            // its unmapped guard. The double-fault IST handles the resulting fault.
            unsafe {
                core::arch::asm!("cli", "mov rsp, {bottom}", "push 0", "ud2",
                    bottom = in(reg) bottom, options(noreturn));
            }
        }
    }
    if cfg!(feature = "test-double-fault") {
        // The first push faults below 0x1000, where the low mapping has been
        // removed. Delivering #PF then faults while stacking its frame.
        // SAFETY: this test deliberately corrupts the active stack to exercise
        // the double-fault handler; it never returns.
        #[cfg(target_arch = "x86_64")]
        unsafe {
            core::arch::asm!("mov rsp, 0x1000", "push 0", "ud2", options(noreturn));
        }
        #[cfg(target_arch = "x86")]
        unsafe {
            core::arch::asm!("mov esp, 0x1000", "push 0", "ud2", options(noreturn));
        }
    }
    if cfg!(feature = "test-exception-error") {
        // Selector 0x38 is beyond the installed GDT and #GP pushes its
        // selector error code. This checks the error-code frame layout.
        // SAFETY: this test deliberately loads an invalid selector to raise #GP.
        unsafe {
            core::arch::asm!("mov ax, 0x38", "mov ds, ax", options(noreturn));
        }
    }
    if cfg!(feature = "test-exception") {
        // SAFETY: UD2 deliberately raises #UD after the new IDT is installed.
        unsafe { core::arch::asm!("ud2", options(noreturn, nomem, nostack)) };
    }
    // Access APIC MMIO only after removing the low aliases.
    let use_apic =
        apic.is_some_and(|(mut window, madt)| interrupt_controller::initialize(&mut window, &madt));
    if use_apic {
        serial_line("AUNIVRA: INTERRUPT_CONTROLLER=APIC");
    } else {
        pic::initialize();
        serial_line("AUNIVRA: INTERRUPT_CONTROLLER=PIC");
    }
    if cfg!(feature = "test-unexpected-irq") {
        // Vector 0x23 is deliberately not assigned to a device. Exercise the
        // fatal path used for an unexpected IRQ after controller setup.
        // SAFETY: the interrupt gate and fatal handler are installed before
        // this deliberate software interrupt.
        unsafe {
            core::arch::asm!("int 0x23", options(noreturn));
        }
    }
    #[cfg(feature = "test-input")]
    {
        // Exercise the spurious-vector return paths before unmasking IRQs.
        // SAFETY: the vectors match the installed controller's spurious IRQ
        // handlers and are invoked synchronously on the boot CPU.
        unsafe {
            if use_apic {
                core::arch::asm!("int 0xff");
            } else {
                core::arch::asm!("int 0x27", "int 0x2f");
            }
        }
        serial_line("AUNIVRA: SPURIOUS_IRQ_RETURNED");
    }
    timer::initialize();
    let devices = input::initialize();
    serial_line(if devices.mouse {
        "AUNIVRA: MOUSE_READY"
    } else {
        "AUNIVRA: MOUSE_UNAVAILABLE"
    });
    if devices.keyboard {
        serial_line("AUNIVRA: KEYBOARD_READY");
        graphics::print(format_args!(
            "Keyboard: PS/2, US layout. Type help for commands.\n"
        ));
    } else {
        serial_line("AUNIVRA: KEYBOARD_UNAVAILABLE");
        graphics::print(format_args!("Keyboard: PS/2 unavailable.\n"));
    }
    if !devices.mouse && !devices.keyboard {
        serial_line("AUNIVRA: IDLE");
    }
    #[cfg(target_arch = "x86_64")]
    if let Some(image) = user_image {
        if !process::run(image, root_physical) {
            serial_line("AUNIVRA: USER_PROCESS_FAILED");
            serial_line("AUNIVRA: BOOT_RECOVERY");
        }
        if process::take_interrupted() {
            graphics::print(format_args!("^C: process interrupted\n"));
        }
    }
    if cfg!(all(target_arch = "x86_64", feature = "verified-boot")) {
        serial_line("AUNIVRA: VERIFIED_SESSION_ENDED");
        halt();
    }
    let mut shell = shell::Shell::new();
    shell.start();
    serial_line("AUNIVRA: KERNEL_SHELL_READY");
    #[cfg(feature = "test-input")]
    input::inject_test_samples();
    let mut reported_ticks = timer::ticks();
    loop {
        match input::wait_event() {
            Ok(Some(event @ input::Event::Key(_))) => {
                shell.handle(event, root_physical);
            }
            Ok(Some(input::Event::Pointer(event))) => {
                let _ = writeln!(
                    SerialWriter,
                    "AUNIVRA: POINTER dx={} dy={} buttons={}",
                    event.dx, event.dy, event.buttons
                );
            }
            Ok(_) => {}
            Err(error) => serial_line(match error {
                input::Error::ControllerLost => {
                    serial_line("AUNIVRA: KEYBOARD_CONTROLLER_LOST");
                    graphics::print(format_args!("Keyboard: controller unavailable.\n"));
                    "AUNIVRA: INPUT_DEGRADED"
                }
                input::Error::KeyboardData => "AUNIVRA: KEYBOARD_DATA_ERROR",
                input::Error::MouseData => "AUNIVRA: MOUSE_DATA_ERROR",
                input::Error::KeyboardOverflow => "AUNIVRA: KEYBOARD_QUEUE_OVERFLOW",
                input::Error::MouseOverflow => "AUNIVRA: MOUSE_QUEUE_OVERFLOW",
                input::Error::NoDevice => "AUNIVRA: INPUT_UNAVAILABLE",
            }),
        }
        let ticks = timer::ticks();
        if ticks != reported_ticks {
            if reported_ticks == 0 && ticks != 0 {
                serial_line("AUNIVRA: TIMER_TICK");
            }
            if ticks / timer::TICKS_PER_SECOND > reported_ticks / timer::TICKS_PER_SECOND {
                serial_line("AUNIVRA: TIMER_ALIVE");
            }
            reported_ticks = ticks;
        }
    }
}

fn report_memory_map(info: &BootInfo) -> bool {
    let identity_limit = if cfg!(target_arch = "x86_64") { 0x1_0000_0000 } else { 0x0040_0000 };
    if !info.valid_map_bounds(identity_limit) {
        serial_line("AUNIVRA: MMAP_INVALID");
        return false;
    }
    let regions = info.memory_map_physical as *const MemoryRegion;
    serial_write("AUNIVRA: MMAP_COUNT=0x");
    serial_hex(info.memory_map_count);
    serial_write("\n");

    let mut usable = 0u64;
    let mut reserved = 0u64;
    let mut kernel_image = 0u64;
    let mut kernel_stack = 0u64;
    let mut boot_info = 0u64;
    let mut loader_reclaimable = 0u64;
    let mut previous: Option<&MemoryRegion> = None;
    for index in 0..info.memory_map_count as usize {
        // SAFETY: loader supplies an identity-mapped array with this count.
        let region = unsafe { &*regions.add(index) };
        if let Err(error) = region.validate_after(previous) {
            serial_line(match error {
                RegionError::Range => "AUNIVRA: MMAP_INVALID_RANGE",
                RegionError::Overlap => "AUNIVRA: MMAP_OVERLAP",
                RegionError::NotCoalesced => "AUNIVRA: MMAP_NOT_COALESCED",
                RegionError::UnknownType => "AUNIVRA: MMAP_UNKNOWN_TYPE",
            });
            return false;
        }
        previous = Some(region);
        let total = match region.kind {
            kind if kind == MemoryType::Usable as u32 => Some(&mut usable),
            kind if kind == MemoryType::Reserved as u32 => Some(&mut reserved),
            kind if kind == MemoryType::KernelImage as u32 => Some(&mut kernel_image),
            kind if kind == MemoryType::KernelStack as u32 => Some(&mut kernel_stack),
            kind if kind == MemoryType::BootInfo as u32 => Some(&mut boot_info),
            kind if kind == MemoryType::LoaderReclaimable as u32 => Some(&mut loader_reclaimable),
            kind if kind == MemoryType::AcpiReclaimable as u32
                || kind == MemoryType::AcpiNvs as u32
                || kind == MemoryType::Framebuffer as u32
                || kind == MemoryType::BadMemory as u32 =>
            {
                None
            }
            _ => {
                serial_line("AUNIVRA: MMAP_UNKNOWN_TYPE");
                return false;
            }
        };
        if let Some(total) = total {
            let Some(sum) = total.checked_add(region.length) else {
                serial_line("AUNIVRA: MMAP_TOTAL_OVERFLOW");
                return false;
            };
            *total = sum;
        }
        #[cfg(feature = "diagnostic-addresses")]
        {
            serial_write("AUNIVRA: MMAP base=0x");
            serial_hex(region.physical_base);
            serial_write(" len=0x");
            serial_hex(region.length);
            serial_write(" type=0x");
            serial_hex(region.kind as u64);
            serial_write("\n");
        }
    }
    serial_write("AUNIVRA: MMAP_TOTAL usable=0x");
    serial_hex(usable);
    serial_write(" reserved=0x");
    serial_hex(reserved);
    serial_write(" kernel_image=0x");
    serial_hex(kernel_image);
    serial_write(" kernel_stack=0x");
    serial_hex(kernel_stack);
    serial_write(" page_tables=0x");
    serial_hex(info.page_table_bytes);
    serial_write(" boot_info=0x");
    serial_hex(info.boot_info_bytes);
    serial_write(" memory_map=0x");
    serial_hex(info.memory_map_bytes);
    serial_write(" loader_reclaimable_classified=0x");
    serial_hex(loader_reclaimable);
    serial_write(" owned_tracked=0x");
    let Some(owned) = kernel_image
        .checked_add(kernel_stack)
        .and_then(|total| total.checked_add(info.page_table_bytes))
        .and_then(|total| total.checked_add(info.boot_info_bytes))
        .and_then(|total| total.checked_add(info.memory_map_bytes))
    else {
        serial_line("AUNIVRA: MMAP_TOTAL_OVERFLOW");
        return false;
    };
    serial_hex(owned);
    serial_write("\n");
    true
}

fn validate_paging_root(root_physical: u64) {
    let root_out_of_range = {
        #[cfg(target_arch = "x86_64")]
        {
            root_physical >= 0x1_0000_0000
        }
        #[cfg(target_arch = "x86")]
        {
            root_physical >= 0x0040_0000
        }
    };
    if root_physical == 0 || root_physical & 0xfff != 0 || root_out_of_range {
        serial_line("AUNIVRA: PAGING_ROOT_INVALID");
        halt();
    }
}

fn remove_identity_map(root_physical: u64) -> u64 {
    // The loaders create trees without shared table pages. Count the root
    // and the hierarchy reachable through retained entries while physical
    // table pointers are still accessible.
    #[cfg(target_arch = "x86_64")]
    let pages = count_tables64(root_physical, 4, 256);
    #[cfg(target_arch = "x86")]
    // SAFETY: the loader owns the aligned, identity-mapped directory.
    let pages = unsafe {
        let directory = core::slice::from_raw_parts(root_physical as *const u32, 1024);
        1 + directory[1..]
            .iter()
            .filter(|&&entry| entry & 0x81 == 1)
            .count() as u64
    };
    #[cfg(target_arch = "x86_64")]
    // SAFETY: root is the physical PML4 page the loader handed to the kernel.
    unsafe {
        core::ptr::write_bytes(root_physical as *mut u64, 0, 256);
        core::arch::asm!("mov cr3, {root}", root = in(reg) root_physical, options(nostack, preserves_flags));
    }
    #[cfg(target_arch = "x86")]
    // SAFETY: root is the physical page directory supplied by the BIOS loader.
    unsafe {
        (root_physical as *mut u32).write(0);
        core::arch::asm!("mov cr3, eax", in("eax") root_physical as u32, options(nostack, preserves_flags));
    }
    pages * 4096
}

#[cfg(target_arch = "x86_64")]
fn count_tables64(physical: u64, level: usize, first_entry: usize) -> u64 {
    if level == 1 {
        return 1;
    }
    // SAFETY: trusted loaders allocate all paging structures in the low
    // identity aperture, outside the excluded image and stack aliases.
    let entries = unsafe { core::slice::from_raw_parts(physical as *const u64, 512) };
    let mut pages = 1;
    for &entry in &entries[first_entry..] {
        // Intel SDM Vol. 3A, 4.5: PS marks leaves in the PD and PDPT.
        if entry & 0x81 == 1 {
            pages += count_tables64(entry & 0x000f_ffff_ffff_f000, level - 1, 0);
        }
    }
    pages
}

fn halt() -> ! {
    loop {
        // SAFETY: terminal kernel path with interrupts disabled.
        unsafe {
            core::arch::asm!("cli; hlt", options(nomem, nostack));
        }
    }
}

fn serial_line(text: &str) {
    serial_write(text);
    serial_byte(b'\n');
}

fn serial_write(text: &str) {
    for byte in text.bytes() {
        serial_byte(byte);
    }
}

fn serial_hex(value: u64) {
    for shift in (0..16).rev() {
        let digit = ((value >> (shift * 4)) & 0xf) as u8;
        let byte = if digit < 10 {
            b'0' + digit
        } else {
            b'a' + digit - 10
        };
        serial_byte(byte);
    }
}

struct SerialWriter;
impl core::fmt::Write for SerialWriter {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        serial_write(text);
        Ok(())
    }
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    serial_line("AUNIVRA: PANIC");
    #[cfg(feature = "diagnostic-addresses")]
    {
        let _ = write!(SerialWriter, "{}", info.message());
        if let Some(location) = info.location() {
            let _ = write!(SerialWriter, " at {}:{}", location.file(), location.line());
        }
        serial_write("\n");
    }
    #[cfg(not(feature = "diagnostic-addresses"))]
    let _ = info;
    #[cfg(feature = "test-panic")]
    {
        // SAFETY: QEMU's isa-debug-exit device is installed by the run script.
        unsafe {
            core::arch::asm!(
                "out dx, eax",
                in("dx") 0xf4u16,
                in("eax") 2u32,
                options(nomem, nostack, preserves_flags)
            );
        }
    }
    loop {
        // SAFETY: same ring-0 halt path as the normal stop condition.
        unsafe {
            core::arch::asm!("cli; hlt", options(nomem, nostack));
        }
    }
}
