use core::{arch::asm, ptr};

use crate::{
    acpi::{ISA_IRQS, MAX_IO_APICS, Madt},
    firmware_mapping::Window,
    pic,
};

const MASKED: u32 = 1 << 16;

#[derive(Clone, Copy, Default)]
struct IoApic {
    base: usize,
    first: u32,
    end: u32,
}

impl IoApic {
    fn read(self, register: u32) -> u32 {
        write(self.base, 0, register);
        read(self.base, 0x10)
    }

    fn write(self, register: u32, value: u32) {
        write(self.base, 0, register);
        write(self.base, 0x10, value);
    }
}

#[derive(Clone, Copy)]
struct Pin {
    io: IoApic,
    register: u32,
}

struct Apic {
    local: usize,
    pins: [Pin; ISA_IRQS.len()],
}

// Initialized with IF clear and accessed only on the boot CPU. The IOAPIC
// selector/data pair is used exclusively during initialization with IF clear.
static mut APIC: Option<Apic> = None;

pub fn initialize(window: &mut Window, madt: &Madt) -> bool {
    if let Some(apic) = configure(window, madt) {
        unsafe { (&raw mut APIC).write(Some(apic)) };
        return true;
    }
    window.clear_mmio(1 + MAX_IO_APICS);
    false
}

fn configure(window: &mut Window, madt: &Madt) -> Option<Apic> {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::__cpuid;
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::__cpuid;

    const MSR_AND_APIC: u32 = (1 << 5) | (1 << 9);
    if __cpuid(1).edx & MSR_AND_APIC != MSR_AND_APIC {
        return None;
    }
    let (low, high): (u32, u32);
    // CPUID confirms IA32_APIC_BASE is available.
    unsafe {
        asm!("rdmsr", in("ecx") 0x1bu32, out("eax") low, out("edx") high,
             options(nomem, nostack, preserves_flags));
    }
    let msr = u64::from(high) << 32 | u64::from(low);
    // The MMIO registers are available in enabled xAPIC mode.
    if msr & 0xc00 != 0x800 || msr & 0x000f_ffff_ffff_f000 != madt.local_apic {
        return None;
    }
    let local = window.map_persistent_mmio(0, madt.local_apic)?;
    let mut io_apics = [IoApic::default(); MAX_IO_APICS];
    for (index, entry) in madt.io_apics[..madt.io_count].iter().enumerate() {
        if entry.physical == madt.local_apic
            || madt.io_apics[..index]
                .iter()
                .any(|other| other.physical == entry.physical)
        {
            return None;
        }
        let mut io = IoApic {
            base: window.map_persistent_mmio(index + 1, entry.physical)?,
            first: entry.first_gsi,
            end: entry.first_gsi,
        };
        let version = io.read(1);
        let pins = ((version >> 16) & 0xff) + 1;
        if version & 0xff == 0 || pins > 120 {
            return None;
        }
        io.end = io.first.checked_add(pins)?;
        if io_apics[..index]
            .iter()
            .any(|other| io.first < other.end && other.first < io.end)
        {
            return None;
        }
        io_apics[index] = io;
    }

    let mut pins = [Pin {
        io: IoApic::default(),
        register: 0,
    }; ISA_IRQS.len()];
    for (index, route) in madt.routes.iter().enumerate() {
        if madt.routes[..index]
            .iter()
            .any(|other| other.gsi == route.gsi)
        {
            return None;
        }
        let io = *io_apics[..madt.io_count]
            .iter()
            .find(|io| (io.first..io.end).contains(&route.gsi))?;
        pins[index] = Pin {
            io,
            register: 0x10 + 2 * (route.gsi - io.first),
        };
    }

    let version = read(local, 0x30);
    let max_lvt = (version >> 16) & 0xff;
    if version & 0xff < 0x10 || max_lvt < 3 {
        return None;
    }
    // All routes are valid. Mask firmware routes before switching the LAPIC
    // out of virtual wire mode. This kernel uses PIT via the IOAPIC.
    if madt.legacy_pic {
        pic::initialize();
    }
    for io in &io_apics[..madt.io_count] {
        for pin in 0..io.end - io.first {
            io.write(0x10 + 2 * pin, MASKED);
        }
    }
    for register in [0x320, 0x350, 0x360] {
        write(local, register, MASKED);
    }
    for (lint, route) in madt.local_nmi.iter().enumerate() {
        if let Some(value) = route {
            write(local, 0x350 + lint * 0x10, *value);
        }
    }
    for (minimum, register) in [(4, 0x340), (5, 0x330), (6, 0x2f0)] {
        if max_lvt >= minimum {
            write(local, register, MASKED);
        }
    }
    write(local, 0x370, MASKED | 0xfe);
    write(local, 0x80, 0);
    write(local, 0xf0, 0x100 | 0xff);

    let destination = read(local, 0x20) & 0xff00_0000;
    for (index, pin) in pins.iter().enumerate() {
        pin.io.write(pin.register + 1, destination);
        pin.io.write(
            pin.register,
            MASKED | madt.routes[index].flags | (0x20 + u32::from(ISA_IRQS[index])),
        );
    }
    Some(Apic { local, pins })
}

fn active() -> Option<&'static Apic> {
    let state = &raw const APIC;
    // Initialization completes on the boot CPU before IRQs can access APIC.
    unsafe { (*state).as_ref() }
}

pub fn unmask(irq: u8) {
    if let Some(apic) = active() {
        if let Some(index) = ISA_IRQS.iter().position(|&line| line == irq) {
            let pin = apic.pins[index];
            pin.io
                .write(pin.register, pin.io.read(pin.register) & !MASKED);
        }
    } else {
        if irq >= 8 {
            pic::unmask(2);
        }
        pic::unmask(irq);
    }
}

pub fn eoi(irq: u8) {
    if let Some(apic) = active() {
        write(apic.local, 0xb0, 0);
    } else {
        pic::eoi(irq);
    }
}

fn read(base: usize, offset: usize) -> u32 {
    // APIC registers are aligned and mapped uncached.
    unsafe { ptr::without_provenance::<u32>(base + offset).read_volatile() }
}

fn write(base: usize, offset: usize, value: u32) {
    unsafe { ptr::without_provenance_mut::<u32>(base + offset).write_volatile(value) };
}

pub fn unexpected_pic_irq(irq: u8) {
    if active().is_none() && !pic::unexpected(irq) {
        return;
    }
    crate::serial_write("AUNIVRA: UNEXPECTED_IRQ vector=0x");
    crate::serial_hex(u64::from(0x20 + irq));
    crate::serial_write("\n");
    crate::halt();
}
