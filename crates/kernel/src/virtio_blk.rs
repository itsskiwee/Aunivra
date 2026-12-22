//! Polled legacy VirtIO block device with a split virtqueue.
use crate::{firmware_mapping::Window, page_allocator::PageAllocator, pci};
use core::{
    arch::asm,
    ptr::{read_volatile, write_volatile},
    sync::atomic::{Ordering, fence},
};

const RING_SLOT: usize = 120;
const DATA_SLOT: usize = 124;
const DMA_LIMIT: u64 = 1 << 32;
const POLLS: usize = 20_000_000;

unsafe fn input8(port: u16) -> u8 {
    let value: u8;
    unsafe { asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack)) };
    value
}
unsafe fn input16(port: u16) -> u16 {
    let value: u16;
    unsafe { asm!("in ax, dx", in("dx") port, out("ax") value, options(nomem, nostack)) };
    value
}
unsafe fn input32(port: u16) -> u32 {
    let value: u32;
    unsafe { asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack)) };
    value
}
unsafe fn output8(port: u16, value: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack)) };
}
unsafe fn output16(port: u16, value: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack)) };
}
unsafe fn output32(port: u16, value: u32) {
    unsafe { asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack)) };
}

pub struct Controller {
    root: u64,
    port: u16,
    ring: u64,
    ring_pages: usize,
    data: u64,
    size: u16,
    used_offset: usize,
    available: u16,
    used: u16,
    sectors: u64,
    read_only: bool,
    flush: bool,
    online: bool,
}

impl Controller {
    pub fn owned_bytes(&self) -> u64 {
        (self.ring_pages as u64 + 1) * 4096
    }

    pub fn initialize(
        root: u64,
        allocator: &mut PageAllocator,
        address: pci::Address,
    ) -> Option<Self> {
        let bar = pci::read(address, 0x10);
        let port = bar & !3;
        if bar & 1 == 0 || port == 0 || port > 0xffe0 {
            return None;
        }
        let port = port as u16;
        let command = pci::read(address, 4) as u16;
        pci::command(address, command | 5);
        unsafe {
            output8(port + 18, 0);
            if input8(port + 18) != 0 {
                return None;
            }
            output8(port + 18, 1);
            output8(port + 18, 3);
        }
        let features = unsafe { input32(port) };
        let size = unsafe {
            output32(port + 4, features & ((1 << 5) | (1 << 9)));
            output16(port + 14, 0);
            input16(port + 12)
        };
        if size < 3 || size > 256 || !size.is_power_of_two() {
            return None;
        }
        let used_offset = (16 * usize::from(size) + 6 + 2 * usize::from(size) + 4095) & !4095;
        let ring_pages = (used_offset + 6 + 8 * usize::from(size)).div_ceil(4096);
        if ring_pages > DATA_SLOT - RING_SLOT {
            return None;
        }
        let mut pages = [0; 5];
        for i in 0..=ring_pages {
            let page = allocator.allocate_page(DMA_LIMIT);
            if page.is_none() || i > 0 && i < ring_pages && page != Some(pages[0] + i as u64 * 4096)
            {
                if let Some(page) = page {
                    let _ = allocator.free_page(page);
                }
                for &page in &pages[..i] {
                    let _ = allocator.free_page(page);
                }
                return None;
            }
            pages[i] = page?;
        }
        let mut controller = Self {
            root,
            port,
            ring: pages[0],
            ring_pages,
            data: pages[ring_pages],
            size,
            used_offset,
            available: 0,
            used: 0,
            sectors: 0,
            read_only: features & (1 << 5) != 0,
            flush: features & (1 << 9) != 0,
            online: true,
        };
        let result = (|| {
            let mut window = Window::install(root)?;
            for (i, &page) in pages[..ring_pages].iter().enumerate() {
                let mapped = window.map_ram_page(RING_SLOT + i, page)?;
                unsafe {
                    core::ptr::write_bytes(mapped, 0, 4096);
                }
            }
            let data = window.map_ram_page(DATA_SLOT, controller.data)?;
            unsafe {
                core::ptr::write_bytes(data, 0, 4096);
                // Suppress interrupts for this polled queue.
                let ring = window.map_ram_page(RING_SLOT, controller.ring)?;
                write_volatile(ring.add(16 * usize::from(size)).cast::<u16>(), 1);
                fence(Ordering::SeqCst);
                output32(port + 8, (controller.ring >> 12) as u32);
                output8(port + 18, 7);
            }
            let low = unsafe { input32(port + 20) };
            let high = unsafe { input32(port + 24) };
            controller.sectors = u64::from(low) | (u64::from(high) << 32);
            (controller.sectors != 0).then_some(())
        })();
        if result.is_none() {
            unsafe {
                output8(port + 18, 0);
            }
            if unsafe { input8(port + 18) } == 0 {
                for &page in &pages[..=ring_pages] {
                    let _ = allocator.free_page(page);
                }
            }
            return None;
        }
        Some(controller)
    }

    pub fn transfer(&mut self, sector: u64, opcode: u32, buffer: &mut [u8; 512]) -> Result<(), ()> {
        // The storage layer uses NVMe-style read, write and flush opcodes.
        if !self.online
            || opcode > 2
            || opcode != 0 && sector >= self.sectors
            || opcode == 1 && self.read_only
            || opcode == 0 && !self.flush
        {
            return Err(());
        }
        let mut window = Window::install(self.root).ok_or(())?;
        let mut ring = core::ptr::null_mut();
        for i in 0..self.ring_pages {
            let page = window
                .map_ram_page(RING_SLOT + i, self.ring + i as u64 * 4096)
                .ok_or(())?;
            if i == 0 {
                ring = page;
            }
        }
        let data = window.map_ram_page(DATA_SLOT, self.data).ok_or(())?;
        let request = match opcode {
            1 => 1u32,
            2 => 0,
            _ => 4,
        };
        unsafe {
            write_volatile(data.cast::<u32>(), request);
            write_volatile(data.add(4).cast::<u32>(), 0);
            write_volatile(data.add(8).cast::<u64>(), sector);
            if opcode == 1 {
                for (i, &byte) in buffer.iter().enumerate() {
                    write_volatile(data.add(16 + i), byte);
                }
            }
            write_volatile(data.add(528), 0xff);
            // Descriptor 0 contains the header, 1 the data and 2 the status.
            descriptor(ring, 0, self.data, 16, 1, if opcode == 0 { 2 } else { 1 });
            descriptor(
                ring,
                1,
                self.data + 16,
                512,
                if opcode == 2 { 3 } else { 1 },
                2,
            );
            descriptor(ring, 2, self.data + 528, 1, 2, 0);
            let avail = ring.add(16 * usize::from(self.size));
            write_volatile(
                avail
                    .add(4 + 2 * usize::from(self.available % self.size))
                    .cast::<u16>(),
                0,
            );
            fence(Ordering::SeqCst);
            self.available = self.available.wrapping_add(1);
            write_volatile(avail.add(2).cast::<u16>(), self.available);
            fence(Ordering::SeqCst);
            output16(self.port + 16, 0);
        }
        let used = unsafe { ring.add(self.used_offset) };
        let next = self.used.wrapping_add(1);
        let mut done = false;
        for _ in 0..POLLS {
            if unsafe { read_volatile(used.add(2).cast::<u16>()) } == next {
                done = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !done {
            self.online = false;
            return Err(());
        }
        fence(Ordering::SeqCst);
        let id = unsafe {
            read_volatile(
                used.add(4 + 8 * usize::from(self.used % self.size))
                    .cast::<u32>(),
            )
        };
        self.used = next;
        if id != 0 || unsafe { read_volatile(data.add(528)) } != 0 {
            return Err(());
        }
        if opcode == 2 {
            for (i, byte) in buffer.iter_mut().enumerate() {
                *byte = unsafe { read_volatile(data.add(16 + i)) };
            }
        }
        Ok(())
    }
}

unsafe fn descriptor(
    ring: *mut u8,
    index: usize,
    address: u64,
    length: u32,
    flags: u16,
    next: u16,
) {
    unsafe {
        let entry = ring.add(index * 16);
        write_volatile(entry.cast::<u64>(), address);
        write_volatile(entry.add(8).cast::<u32>(), length);
        write_volatile(entry.add(12).cast::<u16>(), flags);
        write_volatile(entry.add(14).cast::<u16>(), next);
    }
}
