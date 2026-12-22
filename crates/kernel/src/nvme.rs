//! Synchronous NVMe namespace access through one polled I/O queue.
use crate::{firmware_mapping::Window, page_allocator::PageAllocator, pci};
use core::{
    ptr::{self, read_volatile, write_volatile},
    sync::atomic::{Ordering, fence},
};

const DEPTH: u16 = 16;
const POLLS: usize = 20_000_000;
const RAM_SLOT: usize = 100;
const REG_SLOT: usize = 90;
const BELL_SLOT: usize = 91;
const DMA_LIMIT: u64 = 1 << 32;

#[derive(Clone, Copy)]
struct Queue {
    sq: u64,
    cq: u64,
    tail: u16,
    head: u16,
    phase: u16,
    cid: u16,
    id: u16,
}

impl Queue {
    fn new(sq: u64, cq: u64, id: u16) -> Self {
        Self {
            sq,
            cq,
            tail: 0,
            head: 0,
            phase: 1,
            cid: 0,
            id,
        }
    }
}

pub struct Controller {
    root: u64,
    bar: u64,
    stride: usize,
    admin: Queue,
    io: Queue,
    data: u64,
    sectors: u64,
    online: bool,
}

fn register(window: &mut Window, bar: u64, offset: usize, slot: usize) -> Option<*mut u8> {
    let physical = bar.checked_add(offset as u64)?;
    let base = window.map_mmio(slot, physical & !0xfff)?;
    Some((base + (physical as usize & 0xfff)) as *mut u8)
}

unsafe fn r32(address: *mut u8) -> u32 {
    unsafe { read_volatile(address.cast()) }
}

unsafe fn w32(address: *mut u8, value: u32) {
    unsafe { write_volatile(address.cast(), value) }
}

impl Controller {
    pub fn initialize(
        root: u64,
        allocator: &mut PageAllocator,
        address: pci::Address,
    ) -> Option<Self> {
        let low = pci::read(address, 0x10);
        if low & 1 != 0 || !matches!((low >> 1) & 3, 0 | 2) {
            return None;
        }
        let high = if (low >> 1) & 3 == 2 {
            pci::read(address, 0x14)
        } else {
            0
        };
        let bar = (u64::from(high) << 32) | u64::from(low & !15);
        if bar == 0 || bar & 0xfff != 0 {
            return None;
        }
        let mut window = Window::install(root)?;
        let regs = register(&mut window, bar, 0, REG_SLOT)?;
        let cap = unsafe { read_volatile(regs.cast::<u64>()) };
        // Require the NVM command set, 4 KiB pages, and the requested queue depth.
        if cap & (1 << 37) == 0 || (cap >> 48) & 15 != 0 || (cap & 0xffff) + 1 < u64::from(DEPTH) {
            return None;
        }
        let stride = 4usize.checked_shl(((cap >> 32) & 15) as u32)?;
        let command = pci::read(address, 4) as u16;
        pci::command(address, command | 6);
        if !Self::disable(regs) {
            return None;
        }
        let mut pages = [0; 5];
        for i in 0..pages.len() {
            let Some(page) = allocator.allocate_page(DMA_LIMIT) else {
                for &page in &pages[..i] {
                    let _ = allocator.free_page(page);
                }
                return None;
            };
            pages[i] = page;
        }
        let mut controller = Self {
            root,
            bar,
            stride,
            admin: Queue::new(pages[0], pages[1], 0),
            io: Queue::new(pages[2], pages[3], 1),
            data: pages[4],
            sectors: 0,
            online: true,
        };
        let result = (|| {
            for (i, &page) in pages.iter().enumerate() {
                let mapped = window.map_ram_page(RAM_SLOT + i, page)?;
                unsafe {
                    ptr::write_bytes(mapped, 0, 4096);
                }
            }
            unsafe {
                w32(
                    regs.add(0x24),
                    u32::from(DEPTH - 1) | (u32::from(DEPTH - 1) << 16),
                );
                write_volatile(regs.add(0x28).cast::<u64>(), pages[0]);
                write_volatile(regs.add(0x30).cast::<u64>(), pages[1]);
                w32(regs.add(0x14), 1 | (6 << 16) | (4 << 20));
            }
            if !Self::ready(regs, true) {
                return None;
            }
            // Identify namespace 1 and require 512-byte logical blocks.
            let mut identify = [0; 16];
            identify[0] = 6;
            identify[1] = 1;
            identify[6] = pages[4] as u32;
            identify[7] = (pages[4] >> 32) as u32;
            controller.submit(true, identify)?;
            let data = window.map_ram_page(RAM_SLOT + 4, pages[4])?;
            let sectors = unsafe { read_volatile(data.cast::<u64>()) };
            let format = unsafe { read_volatile(data.add(26)) } & 15;
            let format_info = unsafe { data.add(128 + usize::from(format) * 4) };
            if sectors == 0
                || unsafe {
                    read_volatile(format_info) != 0
                        || read_volatile(format_info.add(1)) != 0
                        || read_volatile(format_info.add(2)) != 9
                }
            {
                return None;
            }
            controller.sectors = sectors;
            let mut cq = [0; 16];
            cq[0] = 5;
            cq[6] = pages[3] as u32;
            cq[7] = (pages[3] >> 32) as u32;
            cq[10] = 1 | (u32::from(DEPTH - 1) << 16);
            cq[11] = 1;
            controller.submit(true, cq)?;
            let mut sq = [0; 16];
            sq[0] = 1;
            sq[6] = pages[2] as u32;
            sq[7] = (pages[2] >> 32) as u32;
            sq[10] = 1 | (u32::from(DEPTH - 1) << 16);
            sq[11] = 1 | (1 << 16);
            controller.submit(true, sq)?;
            Some(())
        })();
        if result.is_none() {
            // Never release DMA pages while the controller might still own them.
            if Self::disable(regs) {
                for page in pages {
                    let _ = allocator.free_page(page);
                }
            }
            return None;
        }
        Some(controller)
    }

    fn ready(regs: *mut u8, enabled: bool) -> bool {
        for _ in 0..POLLS {
            let status = unsafe { r32(regs.add(0x1c)) };
            if status & 2 != 0 {
                return false;
            }
            if (status & 1 != 0) == enabled {
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }

    fn disable(regs: *mut u8) -> bool {
        unsafe {
            let cc = r32(regs.add(0x14));
            w32(regs.add(0x14), cc & !1);
        }
        Self::ready(regs, false)
    }

    fn submit(&mut self, admin: bool, mut command: [u32; 16]) -> Option<()> {
        if !self.online {
            return None;
        }
        let queue = if admin { &mut self.admin } else { &mut self.io };
        let mut window = Window::install(self.root)?;
        let sq = window.map_ram_page(RAM_SLOT, queue.sq)?;
        let cq = window.map_ram_page(RAM_SLOT + 1, queue.cq)?;
        let sq_bell = register(
            &mut window,
            self.bar,
            0x1000 + usize::from(queue.id) * 2 * self.stride,
            BELL_SLOT,
        )?;
        command[0] |= u32::from(queue.cid) << 16;
        unsafe {
            for (i, word) in command.iter().enumerate() {
                write_volatile(
                    sq.add(usize::from(queue.tail) * 64 + i * 4).cast::<u32>(),
                    *word,
                );
            }
        }
        queue.tail = (queue.tail + 1) % DEPTH;
        fence(Ordering::SeqCst);
        unsafe {
            w32(sq_bell, u32::from(queue.tail));
        }
        let completion = unsafe { cq.add(usize::from(queue.head) * 16) };
        let mut status = 0;
        let mut done = false;
        for _ in 0..POLLS {
            status = unsafe { read_volatile(completion.add(14).cast::<u16>()) };
            if status & 1 == queue.phase {
                done = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !done || unsafe { read_volatile(completion.add(12).cast::<u16>()) } != queue.cid {
            self.online = false;
            return None;
        }
        fence(Ordering::SeqCst);
        queue.head += 1;
        if queue.head == DEPTH {
            queue.head = 0;
            queue.phase ^= 1;
        }
        queue.cid = queue.cid.wrapping_add(1);
        let cq_bell = register(
            &mut window,
            self.bar,
            0x1000 + (usize::from(queue.id) * 2 + 1) * self.stride,
            BELL_SLOT,
        )?;
        unsafe {
            w32(cq_bell, u32::from(queue.head));
        }
        (status >> 1 == 0).then_some(())
    }

    pub fn transfer(&mut self, lba: u64, opcode: u32, buffer: &mut [u8; 512]) -> Result<(), ()> {
        if !self.online || opcode > 2 || opcode != 0 && lba >= self.sectors {
            return Err(());
        }
        let mut window = Window::install(self.root).ok_or(())?;
        let data = window.map_ram_page(RAM_SLOT + 4, self.data).ok_or(())?;
        if opcode == 1 {
            for (i, byte) in buffer.iter().enumerate() {
                unsafe {
                    write_volatile(data.add(i), *byte);
                }
            }
        }
        let mut command = [0; 16];
        command[0] = opcode;
        command[1] = 1;
        if opcode != 0 {
            command[6] = self.data as u32;
            command[7] = (self.data >> 32) as u32;
            command[10] = lba as u32;
            command[11] = (lba >> 32) as u32;
        }
        self.submit(false, command).ok_or(())?;
        if opcode == 2 {
            for (i, byte) in buffer.iter_mut().enumerate() {
                *byte = unsafe { read_volatile(data.add(i)) };
            }
        }
        Ok(())
    }
}
