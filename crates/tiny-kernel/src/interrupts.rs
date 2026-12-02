use core::{arch::asm, mem::size_of, ptr};

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Gate {
    offset_low: u16,
    selector: u16,
    zero: u8,
    attributes: u8,
    offset_high: u16,
}

impl Gate {
    const EMPTY: Self = Self { offset_low: 0, selector: 0, zero: 0, attributes: 0, offset_high: 0 };

    fn new(address: u32) -> Self {
        Self {
            offset_low: address as u16,
            selector: 0x08,
            zero: 0,
            attributes: 0x8e,
            offset_high: (address >> 16) as u16,
        }
    }
}

#[repr(C, packed)]
struct Idtr {
    limit: u16,
    base: u32,
}

static mut IDT: [Gate; 33] = [Gate::EMPTY; 33];

unsafe extern "C" {
    static tiny_exception_table: [u32; 32];
    fn tiny_timer_irq();
}

pub fn install() {
    unsafe {
        let idt = ptr::addr_of_mut!(IDT).cast::<Gate>();
        for vector in 0..32 {
            let address = ptr::read_volatile(ptr::addr_of!(tiny_exception_table).cast::<u32>().add(vector));
            ptr::write_volatile(idt.add(vector), Gate::new(address));
        }
        ptr::write_volatile(idt.add(32), Gate::new(tiny_timer_irq as *const () as usize as u32));
        let idtr = Idtr { limit: (size_of::<[Gate; 33]>() - 1) as u16, base: idt as u32 };
        asm!("lidt [{0}]", in(reg) &idtr, options(readonly, nostack, preserves_flags));
    }
}
