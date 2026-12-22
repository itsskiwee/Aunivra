//! Synchronous disk sector access using AHCI DMA or legacy ATA PIO.

#[cfg(target_arch = "x86_64")]
use aunivra_x86_io::outw;
use aunivra_x86_io::{inb, inw, outb};

const SECTOR: usize = 512;
const ATA_DATA: u16 = 0x1f0;
const ATA_SECTOR_COUNT: u16 = 0x1f2;
const ATA_LBA0: u16 = 0x1f3;
const ATA_LBA1: u16 = 0x1f4;
const ATA_LBA2: u16 = 0x1f5;
const ATA_DRIVE: u16 = 0x1f6;
const ATA_STATUS: u16 = 0x1f7;
const ATA_COMMAND: u16 = 0x1f7;
const ATA_READ: u8 = 0x20;
const ATA_BUSY: u8 = 0x80;
const ATA_READY: u8 = 0x40;
const ATA_ERROR: u8 = 0x01;
const ATA_DRQ: u8 = 0x08;
const POLL_LIMIT: usize = 1_000_000;

// A bounded read-through cache for the single synchronous block device.
// Writes invalidate their sector and flushes invalidate the entire cache so
// persistence verification always reads back from the device.
#[cfg(target_arch = "x86_64")]
const CACHE_SLOTS: usize = 64;
#[cfg(target_arch = "x86_64")]
struct CacheEntry {
    lba: u64,
    valid: bool,
    data: [u8; SECTOR],
}
#[cfg(target_arch = "x86_64")]
struct BlockCache {
    entries: [CacheEntry; CACHE_SLOTS],
    next: usize,
    hits: u64,
    misses: u64,
}
#[cfg(target_arch = "x86_64")]
static CACHE: crate::sync::SpinLock<BlockCache> = crate::sync::SpinLock::new(BlockCache {
    entries: [const {
        CacheEntry {
            lba: 0,
            valid: false,
            data: [0; SECTOR],
        }
    }; CACHE_SLOTS],
    next: 0,
    hits: 0,
    misses: 0,
});

#[cfg(target_arch = "x86_64")]
pub fn cache_statistics() -> [u64; 3] {
    let cache = CACHE.lock();
    [cache.hits, cache.misses, CACHE_SLOTS as u64]
}

pub fn initialize(
    root_physical: u64,
    allocator: &mut crate::page_allocator::PageAllocator,
) -> bool {
    #[cfg(target_arch = "x86")]
    let _ = (root_physical, allocator);
    #[cfg(target_arch = "x86_64")]
    {
        if let Some(pci_address) = find_controller() {
            if let Some(controller) = Ahci::initialize(root_physical, allocator, pci_address) {
                // SAFETY: initialization and all sector reads run on the single
                // foreground CPU; the controller is never accessed from an IRQ.
                unsafe { AHCI = Some(controller) };
                crate::serial_line("AUNIVRA: STORAGE_AHCI_READY");
                return true;
            }
            crate::serial_line("AUNIVRA: STORAGE_AHCI_INIT_FAILED");
        }
        #[cfg(feature = "nvme")]
        if let Some(device) =
            crate::pci::devices().find(|d| d.class == 1 && d.subclass == 8 && d.interface == 2)
        {
            if let Some(controller) =
                crate::nvme::Controller::initialize(root_physical, allocator, device.address)
            {
                unsafe { NVME = Some(controller) };
                crate::serial_line("AUNIVRA: STORAGE_NVME_READY");
                return true;
            }
            crate::serial_line("AUNIVRA: STORAGE_NVME_INIT_FAILED");
        }
        #[cfg(feature = "virtio-blk")]
        if let Some(device) = crate::pci::devices().find(|d| d.vendor == 0x1af4 && d.device == 0x1001) {
            if let Some(controller) =
                crate::virtio_blk::Controller::initialize(root_physical, allocator, device.address)
            {
                unsafe { VIRTIO_BLK = Some(controller) };
                crate::serial_line("AUNIVRA: STORAGE_VIRTIO_BLK_READY");
                return true;
            }
            crate::serial_line("AUNIVRA: STORAGE_VIRTIO_BLK_INIT_FAILED");
        }
    }
    crate::serial_line("AUNIVRA: STORAGE_ATA_PIO");
    false
}

pub fn read_sector(lba: u64, output: &mut [u8; SECTOR]) -> Result<(), ()> {
    #[cfg(target_arch = "x86_64")]
    {
        let mut cache = CACHE.lock();
        if let Some(entry) = cache
            .entries
            .iter()
            .find(|entry| entry.valid && entry.lba == lba)
        {
            *output = entry.data;
            cache.hits = cache.hits.saturating_add(1);
            return Ok(());
        }
        cache.misses = cache.misses.saturating_add(1);
        read_sector_uncached(lba, output)?;
        let slot = cache.next;
        cache.entries[slot] = CacheEntry {
            lba,
            valid: true,
            data: *output,
        };
        cache.next = (slot + 1) % CACHE_SLOTS;
        return Ok(());
    }
    #[cfg(target_arch = "x86")]
    read_sector_uncached(lba, output)
}

fn read_sector_uncached(lba: u64, output: &mut [u8; SECTOR]) -> Result<(), ()> {
    #[cfg(all(target_arch = "x86_64", feature = "virtio-blk"))]
    if let Some(controller) = unsafe { (*core::ptr::addr_of_mut!(VIRTIO_BLK)).as_mut() } {
        return controller.transfer(lba, 2, output);
    }
    #[cfg(all(target_arch = "x86_64", feature = "nvme"))]
    if let Some(controller) = unsafe { (*core::ptr::addr_of_mut!(NVME)).as_mut() } {
        return controller.transfer(lba, 2, output);
    }
    #[cfg(target_arch = "x86_64")]
    if let Some(controller) = unsafe { (*core::ptr::addr_of_mut!(AHCI)).as_mut() } {
        return controller.transfer(lba, 0x25, output);
    }
    read_ata_sector(lba, output)
}

/// Only the data-volume driver may issue writes to its validated partition.
#[cfg(target_arch = "x86_64")]
pub(crate) fn write_sector(lba: u64, input: &[u8; SECTOR]) -> Result<(), ()> {
    let mut cache = CACHE.lock();
    for entry in &mut cache.entries {
        if entry.valid && entry.lba == lba {
            entry.valid = false;
        }
    }
    write_sector_uncached(lba, input)
}

#[cfg(target_arch = "x86_64")]
fn write_sector_uncached(lba: u64, input: &[u8; SECTOR]) -> Result<(), ()> {
    #[cfg(feature = "virtio-blk")]
    if let Some(controller) = unsafe { (*core::ptr::addr_of_mut!(VIRTIO_BLK)).as_mut() } {
        let mut buffer = *input;
        return controller.transfer(lba, 1, &mut buffer);
    }
    #[cfg(feature = "nvme")]
    if let Some(controller) = unsafe { (*core::ptr::addr_of_mut!(NVME)).as_mut() } {
        let mut buffer = *input;
        return controller.transfer(lba, 1, &mut buffer);
    }
    if lba >= 1 << 28 {
        return Err(());
    }
    if let Some(controller) = unsafe { (*core::ptr::addr_of_mut!(AHCI)).as_mut() } {
        let mut buffer = *input;
        return controller.transfer(lba, 0x35, &mut buffer);
    }
    unsafe {
        if !wait_ata(|s| s & ATA_BUSY == 0)? {
            return Err(());
        }
        outb(ATA_DRIVE, 0xe0 | ((lba >> 24) as u8 & 15));
        outb(ATA_SECTOR_COUNT, 1);
        outb(ATA_LBA0, lba as u8);
        outb(ATA_LBA1, (lba >> 8) as u8);
        outb(ATA_LBA2, (lba >> 16) as u8);
        outb(ATA_COMMAND, 0x30);
        if !wait_ata(|s| s & ATA_BUSY == 0 && s & ATA_DRQ != 0)? {
            return Err(());
        }
        for word in input.chunks_exact(2) {
            outw(ATA_DATA, u16::from_le_bytes([word[0], word[1]]));
        }
        if !wait_ata(|s| s & (ATA_BUSY | ATA_DRQ) == 0 && s & ATA_READY != 0)? {
            return Err(());
        }
    }
    Ok(())
}

#[cfg(target_arch = "x86_64")]
pub(crate) fn flush() -> Result<(), ()> {
    let mut cache = CACHE.lock();
    for entry in &mut cache.entries {
        entry.valid = false;
    }
    #[cfg(feature = "virtio-blk")]
    if let Some(controller) = unsafe { (*core::ptr::addr_of_mut!(VIRTIO_BLK)).as_mut() } {
        return controller.transfer(0, 0, &mut [0; SECTOR]);
    }
    #[cfg(feature = "nvme")]
    if let Some(controller) = unsafe { (*core::ptr::addr_of_mut!(NVME)).as_mut() } {
        return controller.transfer(0, 0, &mut [0; SECTOR]);
    }
    if let Some(controller) = unsafe { (*core::ptr::addr_of_mut!(AHCI)).as_mut() } {
        return controller.transfer(0, 0xea, &mut [0; SECTOR]);
    }
    unsafe {
        if !wait_ata(|s| s & ATA_BUSY == 0)? {
            return Err(());
        }
        outb(ATA_DRIVE, 0xe0);
        outb(ATA_COMMAND, 0xe7);
        if !wait_ata(|s| s & ATA_BUSY == 0 && s & ATA_READY != 0)? {
            return Err(());
        }
    }
    Ok(())
}

pub fn owned_bytes() -> u64 {
    #[cfg(all(target_arch = "x86_64", feature = "virtio-blk"))]
    if let Some(controller) = unsafe { (*core::ptr::addr_of!(VIRTIO_BLK)).as_ref() } {
        return controller.owned_bytes();
    }
    #[cfg(all(target_arch = "x86_64", feature = "nvme"))]
    if unsafe { (*core::ptr::addr_of!(NVME)).is_some() } {
        return 5 * 4096;
    }
    #[cfg(target_arch = "x86_64")]
    if unsafe { (*core::ptr::addr_of!(AHCI)).is_some() } {
        return 4 * 4096;
    }
    0
}

fn read_ata_sector(lba: u64, output: &mut [u8; SECTOR]) -> Result<(), ()> {
    if lba >= (1 << 28) {
        return Err(());
    }
    // SAFETY: this synchronous path owns the legacy primary-master ATA ports.
    unsafe {
        if !wait_ata(|status| status & ATA_BUSY == 0)? {
            return Err(());
        }
        outb(ATA_DRIVE, 0xe0 | ((lba >> 24) as u8 & 0x0f));
        outb(ATA_SECTOR_COUNT, 1);
        outb(ATA_LBA0, lba as u8);
        outb(ATA_LBA1, (lba >> 8) as u8);
        outb(ATA_LBA2, (lba >> 16) as u8);
        outb(ATA_COMMAND, ATA_READ);
        if !wait_ata(|status| status & ATA_BUSY == 0 && status & ATA_DRQ != 0)? {
            return Err(());
        }
        for words in output.as_chunks_mut::<2>().0 {
            words.copy_from_slice(&inw(ATA_DATA).to_le_bytes());
        }
        let status = inb(ATA_STATUS);
        if status & (ATA_ERROR | ATA_BUSY) != 0 || status & ATA_READY == 0 {
            return Err(());
        }
    }
    Ok(())
}

unsafe fn wait_ata(mut ready: impl FnMut(u8) -> bool) -> Result<bool, ()> {
    for _ in 0..POLL_LIMIT {
        let status = unsafe { inb(ATA_STATUS) };
        if status == 0 || status == 0xff || status & ATA_ERROR != 0 {
            return Ok(false);
        }
        if ready(status) {
            return Ok(true);
        }
        core::hint::spin_loop();
    }
    Err(())
}

#[cfg(target_arch = "x86_64")]
const AHCI_MMIO_SLOT: usize = 256;
#[cfg(target_arch = "x86_64")]
const AHCI_DMA_SLOT: usize = 264;
#[cfg(target_arch = "x86_64")]
const AHCI_PORT_BASE: usize = 0x100;
#[cfg(target_arch = "x86_64")]
const AHCI_PORT_STRIDE: usize = 0x80;
#[cfg(target_arch = "x86_64")]
const AHCI_COMMAND_LIST: usize = 0x00;
#[cfg(target_arch = "x86_64")]
const AHCI_FIS: usize = 0x08;
#[cfg(target_arch = "x86_64")]
const AHCI_INTERRUPT_STATUS: usize = 0x10;
#[cfg(target_arch = "x86_64")]
const AHCI_INTERRUPT_ENABLE: usize = 0x14;
#[cfg(target_arch = "x86_64")]
const AHCI_COMMAND: usize = 0x18;
#[cfg(target_arch = "x86_64")]
const AHCI_TASK_FILE: usize = 0x20;
#[cfg(target_arch = "x86_64")]
const AHCI_SATA_STATUS: usize = 0x28;
#[cfg(target_arch = "x86_64")]
const AHCI_SATA_ERROR: usize = 0x30;
#[cfg(target_arch = "x86_64")]
const AHCI_COMMAND_ISSUE: usize = 0x38;
#[cfg(target_arch = "x86_64")]
const AHCI_SATA_SIGNATURE: usize = 0x24;
#[cfg(target_arch = "x86_64")]
const AHCI_CLASS_MASS_STORAGE: u32 = 0x01;
#[cfg(target_arch = "x86_64")]
const AHCI_SUBCLASS_SATA: u32 = 0x06;
#[cfg(target_arch = "x86_64")]
const AHCI_PROGIF: u32 = 0x01;
#[cfg(target_arch = "x86_64")]
const SATA_SIGNATURE_ATA: u32 = 0x0000_0101;
#[cfg(target_arch = "x86_64")]
const DMA_ADDRESS_LIMIT: u64 = 1 << 32;

#[cfg(target_arch = "x86_64")]
static mut AHCI: Option<Ahci> = None;
#[cfg(all(target_arch = "x86_64", feature = "nvme"))]
static mut NVME: Option<crate::nvme::Controller> = None;
#[cfg(all(target_arch = "x86_64", feature = "virtio-blk"))]
static mut VIRTIO_BLK: Option<crate::virtio_blk::Controller> = None;

#[cfg(target_arch = "x86_64")]
struct Ahci {
    root: u64,
    bar: u64,
    bar_offset: usize,
    port: usize,
    command_list: u64,
    receive_fis: u64,
    command_table: u64,
    data_buffer: u64,
}

#[cfg(target_arch = "x86_64")]
impl Ahci {
    fn initialize(
        root: u64,
        allocator: &mut crate::page_allocator::PageAllocator,
        pci_address: crate::pci::Address,
    ) -> Option<Self> {
        let bar = crate::pci::read(pci_address, 0x24);
        if bar & 1 != 0 || (bar >> 1) & 3 != 0 {
            crate::serial_line("AUNIVRA: STORAGE_AHCI_BAR_UNSUPPORTED");
            return None;
        }
        let bar_physical = u64::from(bar & !0x0f);
        if bar_physical == 0 {
            crate::serial_line("AUNIVRA: STORAGE_AHCI_BAR_ZERO");
            return None;
        }
        let command = crate::pci::read(pci_address, 0x04) as u16;
        crate::pci::command(pci_address, command | 0x0006);

        let mut addresses = [0; 4];
        for index in 0..addresses.len() {
            let Some(address) = allocator.allocate_page(DMA_ADDRESS_LIMIT) else {
                for &allocated in &addresses[..index] {
                    let _ = allocator.free_page(allocated);
                }
                return None;
            };
            addresses[index] = address;
        }
        let controller = Self {
            root,
            bar: bar_physical & !0xfff,
            bar_offset: (bar_physical & 0xfff) as usize,
            port: usize::MAX,
            command_list: addresses[0],
            receive_fis: addresses[1],
            command_table: addresses[2],
            data_buffer: addresses[3],
        };
        let Some(port) = controller.initialize_port(root, bar_physical, addresses) else {
            crate::serial_line("AUNIVRA: STORAGE_AHCI_PORT_INIT_FAILED");
            for address in addresses {
                let _ = allocator.free_page(address);
            }
            return None;
        };
        let mut controller = controller;
        controller.port = port;
        Some(controller)
    }

    fn initialize_port(&self, root: u64, bar_physical: u64, addresses: [u64; 4]) -> Option<usize> {
        let mut window = crate::firmware_mapping::Window::install(root)?;
        let registers = map_hba(&mut window, bar_physical)?;
        unsafe {
            let ghc = read32(registers.add(0x04));
            write32(registers.add(0x04), (ghc | (1 << 31)) & !(1 << 1));
        }
        let implemented = unsafe { read32(registers.add(0x0c)) };
        let capability = unsafe { read32(registers) };
        let port_count = ((capability & 0x1f) + 1) as usize;
        let port = (0..port_count.min(32)).find(|&port| {
            implemented & (1 << port) != 0
                && unsafe {
                    let base = registers.add(AHCI_PORT_BASE + port * AHCI_PORT_STRIDE);
                    read32(base.add(AHCI_SATA_STATUS)) & 0x0f == 3
                        && read32(base.add(AHCI_SATA_SIGNATURE)) == SATA_SIGNATURE_ATA
                }
        });
        let Some(port) = port else {
            crate::serial_line("AUNIVRA: STORAGE_AHCI_NO_DISK");
            return None;
        };
        let (command_list, receive_fis, command_table, data_buffer) =
            map_dma(&mut window, addresses)?;
        let port_registers = unsafe { registers.add(AHCI_PORT_BASE + port * AHCI_PORT_STRIDE) };
        if !stop_port(port_registers) {
            return None;
        }
        unsafe {
            core::ptr::write_bytes(command_list, 0, 4096);
            core::ptr::write_bytes(receive_fis, 0, 4096);
            core::ptr::write_bytes(command_table, 0, 4096);
            core::ptr::write_volatile(
                port_registers.add(AHCI_COMMAND_LIST).cast::<u32>(),
                addresses[0] as u32,
            );
            core::ptr::write_volatile(port_registers.add(AHCI_COMMAND_LIST + 4).cast::<u32>(), 0);
            core::ptr::write_volatile(
                port_registers.add(AHCI_FIS).cast::<u32>(),
                addresses[1] as u32,
            );
            core::ptr::write_volatile(port_registers.add(AHCI_FIS + 4).cast::<u32>(), 0);
            core::ptr::write_volatile(
                port_registers.add(AHCI_INTERRUPT_STATUS).cast::<u32>(),
                u32::MAX,
            );
            core::ptr::write_volatile(port_registers.add(AHCI_INTERRUPT_ENABLE).cast::<u32>(), 0);
            core::ptr::write_volatile(port_registers.add(AHCI_SATA_ERROR).cast::<u32>(), u32::MAX);
        }
        let _ = (command_table, data_buffer);
        let command = unsafe { read32(port_registers.add(AHCI_COMMAND)) };
        unsafe {
            write32(port_registers.add(AHCI_COMMAND), command | (1 << 4) | 1);
        }
        for _ in 0..POLL_LIMIT {
            let command = unsafe { read32(port_registers.add(AHCI_COMMAND)) };
            if command & (1 << 15) != 0 && command & (1 << 14) != 0 {
                return Some(port);
            }
            core::hint::spin_loop();
        }
        None
    }

    fn transfer(&mut self, lba: u64, command: u8, buffer: &mut [u8; SECTOR]) -> Result<(), ()> {
        if lba >= (1 << 28) {
            return Err(());
        }
        let mut window = crate::firmware_mapping::Window::install(self.root).ok_or(())?;
        let bar_physical = self.bar + self.bar_offset as u64;
        let registers = map_hba(&mut window, bar_physical).ok_or(())?;
        let pages = [
            self.command_list,
            self.receive_fis,
            self.command_table,
            self.data_buffer,
        ];
        let (command_list, _, command_table, data_buffer) = map_dma(&mut window, pages).ok_or(())?;
        let port = unsafe { registers.add(AHCI_PORT_BASE + self.port * AHCI_PORT_STRIDE) };
        let task_file = unsafe { read32(port.add(AHCI_TASK_FILE)) };
        if task_file & 0x88 != 0 {
            return Err(());
        }

        unsafe {
            core::ptr::write_bytes(command_list, 0, 32);
            core::ptr::write_bytes(command_table, 0, 144);
            if command == 0x35 {
                for (i, &byte) in buffer.iter().enumerate() {
                    core::ptr::write_volatile(data_buffer.add(i), byte);
                }
            } else {
                core::ptr::write_bytes(data_buffer, 0, SECTOR);
            }
            // One command header: a five-dword register FIS and one PRDT.
            core::ptr::write_volatile(
                command_list.cast::<u16>(),
                if command == 0x35 { 5 | (1 << 6) } else { 5 },
            );
            core::ptr::write_volatile(
                command_list.add(2).cast::<u16>(),
                u16::from(command != 0xea),
            );
            core::ptr::write_volatile(command_list.add(8).cast::<u32>(), self.command_table as u32);
            core::ptr::write_volatile(command_list.add(12).cast::<u32>(), 0);

            // H2D register FIS for READ DMA EXT (one 512-byte sector).
            core::ptr::write_volatile(command_table, 0x27);
            core::ptr::write_volatile(command_table.add(1), 0x80);
            core::ptr::write_volatile(command_table.add(2), command);
            core::ptr::write_volatile(command_table.add(4), lba as u8);
            core::ptr::write_volatile(command_table.add(5), (lba >> 8) as u8);
            core::ptr::write_volatile(command_table.add(6), (lba >> 16) as u8);
            core::ptr::write_volatile(command_table.add(7), 0x40);
            core::ptr::write_volatile(command_table.add(8), (lba >> 24) as u8);
            core::ptr::write_volatile(command_table.add(9), (lba >> 32) as u8);
            core::ptr::write_volatile(command_table.add(10), (lba >> 40) as u8);
            core::ptr::write_volatile(command_table.add(12), 1);
            // PRDT starts at command-table offset 0x80.
            core::ptr::write_volatile(
                command_table.add(0x80).cast::<u32>(),
                self.data_buffer as u32,
            );
            core::ptr::write_volatile(command_table.add(0x84).cast::<u32>(), 0);
            core::ptr::write_volatile(
                command_table.add(0x8c).cast::<u32>(),
                (SECTOR - 1) as u32 | (1 << 31),
            );
            core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
            write32(port.add(AHCI_INTERRUPT_STATUS), u32::MAX);
            write32(port.add(AHCI_COMMAND_ISSUE), 1);
        }

        let mut complete = false;
        for _ in 0..POLL_LIMIT * 10 {
            let issued = unsafe { read32(port.add(AHCI_COMMAND_ISSUE)) };
            if issued & 1 == 0 {
                complete = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !complete
            || unsafe { read32(port.add(AHCI_INTERRUPT_STATUS)) } & (1 << 30) != 0
            || unsafe { read32(port.add(AHCI_TASK_FILE)) } & 1 != 0
        {
            return Err(());
        }
        if command == 0x25 {
            for (index, byte) in buffer.iter_mut().enumerate() {
                *byte = unsafe { core::ptr::read_volatile(data_buffer.add(index)) };
            }
        }
        Ok(())
    }
}

#[cfg(target_arch = "x86_64")]
fn stop_port(port: *mut u8) -> bool {
    unsafe {
        let command = read32(port.add(AHCI_COMMAND));
        write32(port.add(AHCI_COMMAND), command & !1);
    }
    for _ in 0..POLL_LIMIT {
        if unsafe { read32(port.add(AHCI_COMMAND)) } & (1 << 15) == 0 {
            break;
        }
        core::hint::spin_loop();
    }
    unsafe {
        let command = read32(port.add(AHCI_COMMAND));
        write32(port.add(AHCI_COMMAND), command & !(1 << 4));
    }
    for _ in 0..POLL_LIMIT {
        if unsafe { read32(port.add(AHCI_COMMAND)) } & (1 << 14) == 0 {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

#[cfg(target_arch = "x86_64")]
fn map_hba(window: &mut crate::firmware_mapping::Window, bar: u64) -> Option<*mut u8> {
    let page = bar & !0xfff;
    let offset = (bar & 0xfff) as usize;
    let first = window.map_mmio(AHCI_MMIO_SLOT, page)?;
    window.map_mmio(AHCI_MMIO_SLOT + 1, page.checked_add(4096)?)?;
    Some((first + offset) as *mut u8)
}

#[cfg(target_arch = "x86_64")]
fn map_dma(
    window: &mut crate::firmware_mapping::Window,
    pages: [u64; 4],
) -> Option<(*mut u8, *mut u8, *mut u8, *mut u8)> {
    Some((
        window.map_ram_page(AHCI_DMA_SLOT, pages[0])?,
        window.map_ram_page(AHCI_DMA_SLOT + 1, pages[1])?,
        window.map_ram_page(AHCI_DMA_SLOT + 2, pages[2])?,
        window.map_ram_page(AHCI_DMA_SLOT + 3, pages[3])?,
    ))
}

#[cfg(target_arch = "x86_64")]
fn find_controller() -> Option<crate::pci::Address> {
    crate::pci::devices()
        .find(|d| {
            d.class == AHCI_CLASS_MASS_STORAGE as u8
                && d.subclass == AHCI_SUBCLASS_SATA as u8
                && d.interface == AHCI_PROGIF as u8
        })
        .map(|d| d.address)
}

#[cfg(target_arch = "x86_64")]
unsafe fn read32(address: *mut u8) -> u32 {
    unsafe { core::ptr::read_volatile(address.cast::<u32>()) }
}

#[cfg(target_arch = "x86_64")]
unsafe fn write32(address: *mut u8, value: u32) {
    unsafe { core::ptr::write_volatile(address.cast::<u32>(), value) };
}
