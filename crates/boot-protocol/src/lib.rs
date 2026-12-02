#![no_std]

//! Stable, pointer-free data exchanged between Aunivra loaders and kernels.

pub const BOOT_INFO_MAGIC: [u8; 8] = *b"AUNIVRA\0";
pub const BOOT_INFO_VERSION: u32 = 2;

pub const INPUT_EVENT_KEY: u32 = 1;
pub const INPUT_EVENT_POINTER: u32 = 2;
pub const INPUT_KEY_PRESSED: u32 = 1 << 0;
pub const INPUT_KEY_EXTENDED: u32 = 1 << 1;
pub const INPUT_KEY_SHIFT: u32 = 1 << 2;
pub const INPUT_KEY_CONTROL: u32 = 1 << 3;
pub const INPUT_KEY_ALT: u32 = 1 << 4;

/// Fixed-width event record returned by user syscall 2 (`poll_event`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct InputEvent {
    pub kind: u32,
    pub flags: u32,
    pub code: u32,
    pub character: u32,
    pub dx: i32,
    pub dy: i32,
    pub buttons: u32,
}

const _: () = assert!(core::mem::size_of::<InputEvent>() == 28);

/// Framebuffer pixel layouts understood by the kernel console.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FramebufferFormat {
    None = 0,
    Rgbx8888 = 1,
    Bgrx8888 = 2,
    Rgb888 = 3,
    Bgr888 = 4,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryType {
    Usable = 1,
    Reserved = 2,
    AcpiReclaimable = 3,
    AcpiNvs = 4,
    KernelImage = 5,
    KernelStack = 6,
    BootInfo = 7,
    LoaderReclaimable = 8,
    Framebuffer = 9,
    BadMemory = 10,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryRegion {
    pub physical_base: u64,
    pub length: u64,
    pub kind: u32,
    pub attributes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BootInfo {
    pub magic: [u8; 8],
    pub version: u32,
    pub structure_size: u32,
    pub memory_map_physical: u64,
    pub memory_map_count: u64,
    pub kernel_physical_base: u64,
    pub kernel_virtual_base: u64,
    pub kernel_size: u64,
    pub stack_virtual_base: u64,
    pub stack_size: u64,
    /// Physical address of the firmware RSDP, or zero if unavailable.
    pub acpi_rsdp_physical: u64,
    pub framebuffer_physical: u64,
    pub framebuffer_size: u64,
    pub framebuffer_width: u32,
    pub framebuffer_height: u32,
    pub framebuffer_pitch: u32,
    pub framebuffer_format: u32,
    pub page_table_root_physical: u64,
    pub framebuffer_virtual_base: u64,
    /// Bytes allocated for the page tables that remain active at kernel entry.
    pub page_table_bytes: u64,
    /// Bytes reserved for the `BootInfo` object itself.
    pub boot_info_bytes: u64,
    /// Capacity in bytes of the memory-map backing allocation.
    pub memory_map_bytes: u64,
    /// Physical address of the separately loaded read-only user ELF, if any.
    pub user_image_physical: u64,
    /// Exact size in bytes of the user ELF file.
    pub user_image_size: u64,
}

// BIOS stage 2 writes this structure directly in assembly. Keep these
// protocol offsets checked so field changes cannot silently break BIOS boot.
const _: () = {
    assert!(core::mem::offset_of!(BootInfo, magic) == 0x00);
    assert!(core::mem::offset_of!(BootInfo, version) == 0x08);
    assert!(core::mem::offset_of!(BootInfo, structure_size) == 0x0c);
    assert!(core::mem::offset_of!(BootInfo, memory_map_physical) == 0x10);
    assert!(core::mem::offset_of!(BootInfo, memory_map_count) == 0x18);
    assert!(core::mem::offset_of!(BootInfo, kernel_physical_base) == 0x20);
    assert!(core::mem::offset_of!(BootInfo, kernel_virtual_base) == 0x28);
    assert!(core::mem::offset_of!(BootInfo, kernel_size) == 0x30);
    assert!(core::mem::offset_of!(BootInfo, stack_virtual_base) == 0x38);
    assert!(core::mem::offset_of!(BootInfo, stack_size) == 0x40);
    assert!(core::mem::offset_of!(BootInfo, acpi_rsdp_physical) == 0x48);
    assert!(core::mem::offset_of!(BootInfo, framebuffer_physical) == 0x50);
    assert!(core::mem::offset_of!(BootInfo, framebuffer_size) == 0x58);
    assert!(core::mem::offset_of!(BootInfo, framebuffer_width) == 0x60);
    assert!(core::mem::offset_of!(BootInfo, framebuffer_height) == 0x64);
    assert!(core::mem::offset_of!(BootInfo, framebuffer_pitch) == 0x68);
    assert!(core::mem::offset_of!(BootInfo, framebuffer_format) == 0x6c);
    assert!(core::mem::offset_of!(BootInfo, page_table_root_physical) == 0x70);
    assert!(core::mem::offset_of!(BootInfo, framebuffer_virtual_base) == 0x78);
    assert!(core::mem::offset_of!(BootInfo, page_table_bytes) == 0x80);
    assert!(core::mem::offset_of!(BootInfo, boot_info_bytes) == 0x88);
    assert!(core::mem::offset_of!(BootInfo, memory_map_bytes) == 0x90);
    assert!(core::mem::offset_of!(BootInfo, user_image_physical) == 0x98);
    assert!(core::mem::offset_of!(BootInfo, user_image_size) == 0xa0);
    assert!(core::mem::size_of::<BootInfo>() == 0xa8);
};

impl BootInfo {
    pub const fn new() -> Self {
        Self {
            magic: BOOT_INFO_MAGIC,
            version: BOOT_INFO_VERSION,
            structure_size: core::mem::size_of::<Self>() as u32,
            memory_map_physical: 0,
            memory_map_count: 0,
            kernel_physical_base: 0,
            kernel_virtual_base: 0,
            kernel_size: 0,
            stack_virtual_base: 0,
            stack_size: 0,
            acpi_rsdp_physical: 0,
            framebuffer_physical: 0,
            framebuffer_size: 0,
            framebuffer_width: 0,
            framebuffer_height: 0,
            framebuffer_pitch: 0,
            framebuffer_format: 0,
            page_table_root_physical: 0,
            framebuffer_virtual_base: 0,
            page_table_bytes: 0,
            boot_info_bytes: 0,
            memory_map_bytes: 0,
            user_image_physical: 0,
            user_image_size: 0,
        }
    }
}

impl Default for BootInfo {
    fn default() -> Self {
        Self::new()
    }
}
