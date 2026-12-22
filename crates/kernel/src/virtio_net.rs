//! Legacy VirtIO network interface using polled split queues.
use crate::{firmware_mapping::Window, page_allocator::PageAllocator, pci, sync::SpinLock};
use core::{
    arch::asm,
    ptr::{read_volatile, write_volatile},
    sync::atomic::{Ordering, fence},
};

const DMA_LIMIT: u64 = 1 << 32;
const POLLS: usize = 20_000_000;
const RX_SLOT: usize = 130;
const TX_SLOT: usize = 134;
const RX_DATA: usize = 140;
const TX_DATA: usize = 141;
const HEADER: usize = 10;
const BUFFER: usize = 2048;
pub const MAX_FRAME: usize = 1514;

unsafe fn in8(port: u16) -> u8 {
    let value: u8;
    unsafe { asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack)) };
    value
}
unsafe fn in16(port: u16) -> u16 {
    let value: u16;
    unsafe { asm!("in ax, dx", in("dx") port, out("ax") value, options(nomem, nostack)) };
    value
}
unsafe fn in32(port: u16) -> u32 {
    let value: u32;
    unsafe { asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack)) };
    value
}
unsafe fn out8(port: u16, value: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack)) };
}
unsafe fn out16(port: u16, value: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack)) };
}
unsafe fn out32(port: u16, value: u32) {
    unsafe { asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack)) };
}

struct Queue {
    ring: u64,
    pages: usize,
    size: u16,
    used_offset: usize,
    available: u16,
    used: u16,
}

impl Queue {
    fn allocate(allocator: &mut PageAllocator, size: u16) -> Option<Self> {
        if size < 4 || size > 256 || !size.is_power_of_two() {
            return None;
        }
        let used_offset = (16 * usize::from(size) + 6 + 2 * usize::from(size) + 4095) & !4095;
        let pages = (used_offset + 6 + 8 * usize::from(size)).div_ceil(4096);
        let mut ring = 0;
        for i in 0..pages {
            let page = allocator.allocate_page(DMA_LIMIT);
            if page.is_none() || i != 0 && page != Some(ring + i as u64 * 4096) {
                if let Some(page) = page {
                    let _ = allocator.free_page(page);
                }
                for j in 0..i {
                    let _ = allocator.free_page(ring + j as u64 * 4096);
                }
                return None;
            }
            if i == 0 {
                ring = page?;
            }
        }
        Some(Self {
            ring,
            pages,
            size,
            used_offset,
            available: 0,
            used: 0,
        })
    }

    fn free(&self, allocator: &mut PageAllocator) {
        for i in 0..self.pages {
            let _ = allocator.free_page(self.ring + i as u64 * 4096);
        }
    }

    fn map(&self, window: &mut Window, slot: usize) -> Option<*mut u8> {
        let mut first = core::ptr::null_mut();
        for i in 0..self.pages {
            let page = window.map_ram_page(slot + i, self.ring + i as u64 * 4096)?;
            if i == 0 {
                first = page;
            }
        }
        Some(first)
    }

    fn post(&mut self, ring: *mut u8, address: u64, length: u32, writable: bool) {
        unsafe {
            write_volatile(ring.cast::<u64>(), address);
            write_volatile(ring.add(8).cast::<u32>(), length);
            write_volatile(ring.add(12).cast::<u16>(), if writable { 2 } else { 0 });
            write_volatile(ring.add(14).cast::<u16>(), 0);
            let avail = ring.add(16 * usize::from(self.size));
            write_volatile(avail.cast::<u16>(), 1);
            write_volatile(
                avail
                    .add(4 + 2 * usize::from(self.available % self.size))
                    .cast::<u16>(),
                0,
            );
            fence(Ordering::SeqCst);
            self.available = self.available.wrapping_add(1);
            write_volatile(avail.add(2).cast::<u16>(), self.available);
        }
    }

    fn completion(&mut self, ring: *mut u8) -> Option<u32> {
        let used = unsafe { ring.add(self.used_offset) };
        let next = self.used.wrapping_add(1);
        if unsafe { read_volatile(used.add(2).cast::<u16>()) } != next {
            return None;
        }
        fence(Ordering::SeqCst);
        let entry = unsafe { used.add(4 + 8 * usize::from(self.used % self.size)) };
        let id = unsafe { read_volatile(entry.cast::<u32>()) };
        let length = unsafe { read_volatile(entry.add(4).cast::<u32>()) };
        self.used = next;
        (id == 0).then_some(length)
    }
}

struct Device {
    root: u64,
    port: u16,
    mac: [u8; 6],
    rx: Queue,
    tx: Queue,
    rx_data: u64,
    tx_data: u64,
    online: bool,
}

static DEVICE: SpinLock<Option<Device>> = SpinLock::new(None);

pub fn initialize(root: u64, allocator: &mut PageAllocator) {
    let Some(device) = pci::devices().find(|d| d.vendor == 0x1af4 && d.device == 0x1000) else {
        return;
    };
    let result = Device::initialize(root, allocator, device.address);
    if result.is_some() {
        *DEVICE.lock() = result;
        crate::serial_line("AUNIVRA: VIRTIO_NET_READY");
    } else {
        crate::serial_line("AUNIVRA: VIRTIO_NET_INIT_FAILED");
    }
}

impl Device {
    fn initialize(root: u64, allocator: &mut PageAllocator, address: pci::Address) -> Option<Self> {
        let bar = pci::read(address, 0x10);
        let port = bar & !3;
        if bar & 1 == 0 || port == 0 || port > 0xffe0 {
            return None;
        }
        let port = port as u16;
        pci::command(address, pci::read(address, 4) as u16 | 5);
        unsafe {
            out8(port + 18, 0);
            if in8(port + 18) != 0 {
                return None;
            }
            out8(port + 18, 1);
            out8(port + 18, 3);
        }
        if unsafe { in32(port) } & (1 << 5) == 0 {
            return None;
        }
        let mut mac = [0; 6];
        unsafe {
            out32(port + 4, 1 << 5);
            for (i, byte) in mac.iter_mut().enumerate() {
                *byte = in8(port + 20 + i as u16);
            }
            out16(port + 14, 0);
        }
        if mac[0] & 1 != 0 || mac == [0; 6] {
            return None;
        }
        let rx_size = unsafe { in16(port + 12) };
        unsafe {
            out16(port + 14, 1);
        }
        let tx_size = unsafe { in16(port + 12) };
        let rx = Queue::allocate(allocator, rx_size)?;
        let Some(tx) = Queue::allocate(allocator, tx_size) else {
            rx.free(allocator);
            return None;
        };
        let Some(rx_data) = allocator.allocate_page(DMA_LIMIT) else {
            rx.free(allocator);
            tx.free(allocator);
            return None;
        };
        let Some(tx_data) = allocator.allocate_page(DMA_LIMIT) else {
            rx.free(allocator);
            tx.free(allocator);
            let _ = allocator.free_page(rx_data);
            return None;
        };
        let mut dev = Self {
            root,
            port,
            mac,
            rx,
            tx,
            rx_data,
            tx_data,
            online: true,
        };
        let initialized = (|| {
            let mut window = Window::install(root)?;
            let rx = dev.rx.map(&mut window, RX_SLOT)?;
            let tx = dev.tx.map(&mut window, TX_SLOT)?;
            let receive = window.map_ram_page(RX_DATA, rx_data)?;
            let transmit = window.map_ram_page(TX_DATA, tx_data)?;
            unsafe {
                core::ptr::write_bytes(rx, 0, dev.rx.pages * 4096);
                core::ptr::write_bytes(tx, 0, dev.tx.pages * 4096);
                core::ptr::write_bytes(receive, 0, 4096);
                core::ptr::write_bytes(transmit, 0, 4096);
                out16(port + 14, 0);
                out32(port + 8, (dev.rx.ring >> 12) as u32);
                out16(port + 14, 1);
                out32(port + 8, (dev.tx.ring >> 12) as u32);
            }
            dev.rx.post(rx, rx_data, BUFFER as u32, true);
            fence(Ordering::SeqCst);
            unsafe {
                out8(port + 18, 7);
                out16(port + 16, 0);
            }
            Some(())
        })();
        if initialized.is_none() {
            unsafe {
                out8(port + 18, 0);
            }
            if unsafe { in8(port + 18) } == 0 {
                dev.rx.free(allocator);
                dev.tx.free(allocator);
                let _ = allocator.free_page(rx_data);
                let _ = allocator.free_page(tx_data);
            }
            return None;
        }
        Some(dev)
    }

    fn receive(&mut self, frame: &mut [u8; MAX_FRAME]) -> Option<usize> {
        if !self.online {
            return None;
        }
        let mut window = Window::install(self.root)?;
        let ring = self.rx.map(&mut window, RX_SLOT)?;
        let data = window.map_ram_page(RX_DATA, self.rx_data)?;
        let length = self.rx.completion(ring)?;
        let result = if length >= HEADER as u32
            && length <= (HEADER + MAX_FRAME) as u32
            && unsafe { read_volatile(data) == 0 && read_volatile(data.add(1)) == 0 }
        {
            let count = length as usize - HEADER;
            for (i, byte) in frame[..count].iter_mut().enumerate() {
                *byte = unsafe { read_volatile(data.add(HEADER + i)) };
            }
            Some(count)
        } else {
            None
        };
        self.rx.post(ring, self.rx_data, BUFFER as u32, true);
        unsafe {
            out16(self.port + 16, 0);
        }
        result
    }

    fn transmit(&mut self, frame: &[u8]) -> Option<()> {
        if !self.online || frame.len() > MAX_FRAME || frame.len() < 14 {
            return None;
        }
        let mut window = Window::install(self.root)?;
        let ring = self.tx.map(&mut window, TX_SLOT)?;
        let data = window.map_ram_page(TX_DATA, self.tx_data)?;
        unsafe {
            core::ptr::write_bytes(data, 0, HEADER);
            for (i, &byte) in frame.iter().enumerate() {
                write_volatile(data.add(HEADER + i), byte);
            }
        }
        self.tx
            .post(ring, self.tx_data, (HEADER + frame.len()) as u32, false);
        unsafe {
            out16(self.port + 16, 1);
        }
        for _ in 0..POLLS {
            if self.tx.completion(ring).is_some() {
                return Some(());
            }
            core::hint::spin_loop();
        }
        self.online = false;
        None
    }
}

pub fn mac() -> Option<[u8; 6]> {
    DEVICE.lock().as_ref().map(|d| d.mac)
}
pub fn owned_bytes() -> u64 {
    DEVICE
        .lock()
        .as_ref()
        .map_or(0, |d| (d.rx.pages + d.tx.pages + 2) as u64 * 4096)
}
pub fn receive(frame: &mut [u8; MAX_FRAME]) -> Option<usize> {
    DEVICE.lock().as_mut()?.receive(frame)
}
pub fn transmit(frame: &[u8]) -> Option<()> {
    DEVICE.lock().as_mut()?.transmit(frame)
}
