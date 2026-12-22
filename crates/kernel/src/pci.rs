//! PCI configuration mechanism 1 and bridge-aware PCI/PCIe discovery.
//! Configuration access is serialized on the boot CPU with interrupts disabled.
use core::arch::asm;

#[derive(Clone, Copy)]
pub struct Address {
    pub bus: u8,
    pub device: u8,
    pub function: u8,
}

#[derive(Clone, Copy)]
pub struct Device {
    pub address: Address,
    pub vendor: u16,
    pub device: u16,
    pub class: u8,
    pub subclass: u8,
    pub interface: u8,
    pub revision: u8,
    pub header: u8,
}

fn selector(a: Address, offset: u8) -> u32 {
    0x8000_0000
        | u32::from(a.bus) << 16
        | u32::from(a.device) << 11
        | u32::from(a.function) << 8
        | u32::from(offset & 0xfc)
}

pub fn read(a: Address, offset: u8) -> u32 {
    let value: u32;
    unsafe {
        asm!("out dx, eax", in("dx") 0xcf8u16, in("eax") selector(a, offset), options(nostack, preserves_flags));
        asm!("in eax, dx", in("dx") 0xcfcu16, out("eax") value, options(nostack, preserves_flags));
    }
    value
}

/// Write only the command register. The adjacent status register contains W1C bits.
pub fn command(a: Address, value: u16) {
    unsafe {
        asm!("out dx, eax", in("dx") 0xcf8u16, in("eax") selector(a, 4), options(nostack, preserves_flags));
        asm!("out dx, ax", in("dx") 0xcfcu16, in("ax") value, options(nostack, preserves_flags));
    }
}

pub struct Devices {
    buses: [u8; 256],
    seen: [bool; 256],
    count: usize,
    bus: usize,
    device: u8,
    function: u8,
    functions: u8,
}

pub fn devices() -> Devices {
    let mut scan = Devices {
        buses: [0; 256],
        seen: [false; 256],
        count: 1,
        bus: 0,
        device: 0,
        function: 0,
        functions: 1,
    };
    scan.seen[0] = true;
    scan
}

/// Scan every bus in PCI segment zero through configuration mechanism 1.
/// This also finds host bridges outside the bus-zero bridge hierarchy.
pub fn all_devices() -> Devices {
    let mut scan = devices();
    for (index, bus) in scan.buses.iter_mut().enumerate() {
        *bus = index as u8;
    }
    scan.seen.fill(true);
    scan.count = 256;
    scan
}

pub fn report_inventory() {
    use core::fmt::Write;
    let mut count = 0usize;
    let mut output = crate::SerialWriter;
    for device in all_devices() {
        if count < 256 {
            let a = device.address;
            let _ = writeln!(output, "AUNIVRA: PCI {:02x}:{:02x}.{} vendor={:04x} device={:04x} class={:02x}{:02x}{:02x}",
                a.bus, a.device, a.function, device.vendor, device.device, device.class, device.subclass, device.interface);
        }
        count += 1;
    }
    let _ = writeln!(output, "AUNIVRA: PCI_INVENTORY count={} reported={}", count, count.min(256));
}

impl Devices {
    fn enqueue(&mut self, bus: u8) {
        if !self.seen[bus as usize] && self.count < self.buses.len() {
            self.seen[bus as usize] = true;
            self.buses[self.count] = bus;
            self.count += 1;
        }
    }

    fn advance(&mut self) {
        self.function += 1;
        if self.function >= self.functions {
            self.function = 0;
            self.functions = 1;
            self.device += 1;
            if self.device == 32 {
                self.device = 0;
                self.bus += 1;
            }
        }
    }
}

impl Iterator for Devices {
    type Item = Device;
    fn next(&mut self) -> Option<Device> {
        while self.bus < self.count {
            let address = Address {
                bus: self.buses[self.bus],
                device: self.device,
                function: self.function,
            };
            let id = read(address, 0);
            if id as u16 == 0xffff {
                self.advance();
                continue;
            }
            let header = (read(address, 0x0c) >> 16) as u8;
            if self.function == 0 && header & 0x80 != 0 {
                self.functions = 8;
            }
            let class = read(address, 8);
            let result = Device {
                address,
                vendor: id as u16,
                device: (id >> 16) as u16,
                class: (class >> 24) as u8,
                subclass: (class >> 16) as u8,
                interface: (class >> 8) as u8,
                revision: class as u8,
                header: header & 0x7f,
            };
            if result.class == 6 && result.subclass == 4 && result.header == 1 {
                let buses = read(address, 0x18);
                let secondary = (buses >> 8) as u8;
                let subordinate = (buses >> 16) as u8;
                if secondary != 0 && secondary <= subordinate {
                    self.enqueue(secondary);
                }
            }
            self.advance();
            return Some(result);
        }
        None
    }
}
