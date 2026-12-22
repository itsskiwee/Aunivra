//! Ring-0 interrupt gates and flat segments (Intel SDM Vol. 3A, sections 3.4, 6.10).
use core::{arch::{asm, global_asm}, sync::atomic::{AtomicU32, Ordering}};

use crate::emergency_stack;

const CODE_SELECTOR: u16 = 8;
const DATA_SELECTOR: u16 = 16;
#[cfg(target_arch = "x86_64")]
pub const USER_CODE_SELECTOR: u16 = 0x2b;
#[cfg(target_arch = "x86_64")]
pub const USER_DATA_SELECTOR: u16 = 0x33;
#[cfg(target_arch = "x86_64")]
const SYSCALL_VECTOR: usize = 0x80;
const IRQ12_VECTOR: usize = 0x2c;
const IRQ1_VECTOR: usize = 0x21;
const IRQ0_VECTOR: usize = 0x20;

#[cfg(target_arch = "x86_64")]
const CODE_DESCRIPTOR: u64 = 0x00af_9b00_0000_ffff;
#[cfg(target_arch = "x86")]
const CODE_DESCRIPTOR: u64 = 0x00cf_9b00_0000_ffff;
// LTR sets the busy bit in the current TSS descriptor.
#[cfg_attr(target_arch = "x86_64", unsafe(link_section = ".ro_after_init"))]
static mut GDT: [u64; 7] = [
    0,
    CODE_DESCRIPTOR,
    0x00cf_9300_0000_ffff,
    0,
    0,
    // Set accessed bits up front so the CPU never writes the sealed GDT.
    0x00af_fb00_0000_ffff,
    0x00cf_f300_0000_ffff,
];
#[cfg(target_arch = "x86_64")]
const _: () = {
    assert!(USER_CODE_SELECTOR == 0x2b);
    assert!(USER_DATA_SELECTOR == 0x33);
};

#[repr(C, packed)]
struct TablePointer {
    limit: u16,
    base: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Gate {
    offset_low: u16,
    selector: u16,
    flags: u16,
    offset_high: u16,
    #[cfg(target_arch = "x86_64")]
    offset_upper: u32,
    #[cfg(target_arch = "x86_64")]
    reserved: u32,
}

impl Gate {
    const fn new(address: usize) -> Self {
        Self {
            offset_low: address as u16,
            selector: CODE_SELECTOR,
            flags: 0x8e00,
            offset_high: (address >> 16) as u16,
            #[cfg(target_arch = "x86_64")]
            offset_upper: (address >> 32) as u32,
            #[cfg(target_arch = "x86_64")]
            reserved: 0,
        }
    }
}

#[cfg_attr(target_arch = "x86_64", unsafe(link_section = ".ro_after_init"))]
static mut IDT: [Gate; 256] = [Gate::new(0); 256];

unsafe extern "C" {
    static exception_entries: [usize; 32];
    fn unexpected_interrupt();
    fn unexpected_irq_23();
    fn nmi_interrupt();
    fn pic_irq7_interrupt();
    fn pic_irq15_interrupt();
    fn spurious_interrupt();
    fn mouse_interrupt();
    fn keyboard_interrupt();
    fn timer_interrupt();
    fn load_gdt(pointer: *const TablePointer, code: usize, data: usize);
}

pub fn install() {
    let gdt = TablePointer {
        limit: (size_of::<[u64; 7]>() - 1) as u16,
        base: (&raw const GDT).addr(),
    };
    let idt = TablePointer {
        limit: (size_of::<[Gate; 256]>() - 1) as u16,
        base: (&raw const IDT).addr(),
    };
    // SAFETY: boot enters with IF clear. The one boot CPU owns the IDT, and
    // all entries, GDT descriptors and the current stack are kernel-mapped.
    unsafe {
        let table = &raw mut IDT;
        for (vector, gate) in (*table).iter_mut().enumerate() {
            let entry = match vector {
                2 => nmi_interrupt as *const () as usize,
                0..=31 => exception_entries[vector],
                IRQ12_VECTOR => mouse_interrupt as *const () as usize,
                IRQ1_VECTOR => keyboard_interrupt as *const () as usize,
                IRQ0_VECTOR => timer_interrupt as *const () as usize,
                0x23 => unexpected_irq_23 as *const () as usize,
                0x27 => pic_irq7_interrupt as *const () as usize,
                0x2f => pic_irq15_interrupt as *const () as usize,
                0xff => spurious_interrupt as *const () as usize,
                _ => unexpected_interrupt as *const () as usize,
            };
            *gate = Gate::new(entry);
        }
        #[cfg(target_arch = "x86_64")]
        {
            let mut syscall_gate = Gate::new(crate::process_context::syscall_entry());
            syscall_gate.flags = 0xee00; // Present DPL3 interrupt gate.
            (*table)[SYSCALL_VECTOR] = syscall_gate;
        }
        let double_fault = &mut (*table)[8];
        #[cfg(target_arch = "x86_64")]
        {
            double_fault.flags |= 1; // IST1
            (*table)[2].flags |= 2; // IST2
        }
        #[cfg(target_arch = "x86")]
        {
            *double_fault = Gate::new(0);
            double_fault.selector = emergency_stack::DOUBLE_FAULT_SELECTOR;
            double_fault.flags = 0x8500; // Present ring-0 task gate
        }
        let descriptors = emergency_stack::descriptors();
        (&raw mut GDT)
            .cast::<u64>()
            .add(3)
            .cast::<[u64; 2]>()
            .write(descriptors);
        load_gdt(&gdt, CODE_SELECTOR.into(), DATA_SELECTOR.into());
        emergency_stack::load();
        asm!("lidt [{0}]", in(reg) &idt, options(readonly, nostack, preserves_flags));
    }
}

// An NMI can interrupt any critical section. Keep its handler free of locks,
// allocation, and serial output. Drain the count from the ordinary timer IRQ.
static PENDING_NMIS: AtomicU32 = AtomicU32::new(0);

#[unsafe(no_mangle)]
extern "C" fn nmi_irq() {
    #[cfg(target_arch = "x86_64")]
    crate::trace::interrupt(3);
    PENDING_NMIS.fetch_add(1, Ordering::Relaxed);
}

pub fn report_nmis() {
    let count = PENDING_NMIS.swap(0, Ordering::Relaxed);
    if count != 0 {
        let _ = core::fmt::Write::write_fmt(&mut crate::SerialWriter,
            format_args!("AUNIVRA: NMI_HANDLED count={}\n", count));
    }
}

#[unsafe(no_mangle)]
extern "C" fn kernel_exception(frame: *const usize) -> ! {
    // The stubs place the vector and a uniform error-code slot above the
    // hardware return frame. The 32-bit double-fault task has only an error
    // code on its stack, with the old EIP stored in the outgoing TSS.
    let vector = unsafe { frame.read() };
    let error = unsafe { frame.add(1).read() };
    #[cfg(all(feature = "diagnostic-addresses", target_arch = "x86"))]
    let ip = if vector == 8 {
        emergency_stack::saved_instruction_pointer()
    } else {
        unsafe { frame.add(2).read() }
    };
    #[cfg(all(feature = "diagnostic-addresses", target_arch = "x86_64"))]
    let ip = unsafe { frame.add(2).read() };

    super::serial_write(if vector >= 32 && vector != 256 {
        "AUNIVRA: UNEXPECTED_IRQ vector=0x"
    } else {
        "AUNIVRA: EXCEPTION vector=0x"
    });
    super::serial_hex(vector as u64);
    super::serial_write(" error=0x");
    super::serial_hex(error as u64);
    #[cfg(feature = "diagnostic-addresses")]
    {
        super::serial_write(" ip=0x");
        super::serial_hex(ip as u64);
    }
    #[cfg(all(feature = "diagnostic-addresses", target_arch = "x86_64"))]
    if vector == 14 {
        let address: u64;
        unsafe {
            asm!("mov {}, cr2", out(reg) address, options(nomem, nostack, preserves_flags));
        }
        super::serial_write(" cr2=0x");
        super::serial_hex(address);
    }
    super::serial_write("\n");
    #[cfg(target_arch = "x86_64")]
    if vector == 18 {
        report_machine_check();
    }
    super::halt()
}

#[cfg(target_arch = "x86_64")]
fn report_machine_check() {
    use core::arch::x86_64::__cpuid;
    if __cpuid(1).edx & (1 << 14) == 0 {
        crate::serial_line("AUNIVRA: MACHINE_CHECK_MCA_UNAVAILABLE");
        return;
    }
    fn msr(register: u32) -> u64 {
        let (low, high): (u32, u32);
        unsafe { asm!("rdmsr", in("ecx") register, out("eax") low, out("edx") high, options(nostack)); }
        u64::from(high) << 32 | u64::from(low)
    }
    let cap = msr(0x179);
    let _ = core::fmt::Write::write_fmt(&mut crate::SerialWriter,
        format_args!("AUNIVRA: MACHINE_CHECK cap={:016x} status={:016x}\n", cap, msr(0x17a)));
    for bank in 0..(cap as u8).min(32) {
        let status = msr(0x401 + 4 * u32::from(bank));
        if status & (1 << 63) != 0 {
            let _ = core::fmt::Write::write_fmt(&mut crate::SerialWriter,
                format_args!("AUNIVRA: MACHINE_CHECK_BANK bank={} status={:016x}\n", bank, status));
            #[cfg(feature = "diagnostic-addresses")]
            {
                let address = if status & (1 << 58) != 0 { msr(0x402 + 4 * u32::from(bank)) } else { 0 };
                let misc = if status & (1 << 59) != 0 { msr(0x403 + 4 * u32::from(bank)) } else { 0 };
                let _ = core::fmt::Write::write_fmt(&mut crate::SerialWriter,
                    format_args!("AUNIVRA: MACHINE_CHECK_DETAILS address={:016x} misc={:016x}\n", address, misc));
            }
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn pic_irq7() {
    super::interrupt_controller::unexpected_pic_irq(7);
}

#[unsafe(no_mangle)]
extern "C" fn pic_irq15() {
    super::interrupt_controller::unexpected_pic_irq(15);
}

global_asm!(
    ".macro exception vector, has_error=0",
    "exception_\\vector:",
    ".if !\\has_error",
    "push 0",
    ".endif",
    "push \\vector",
    "jmp exception_common",
    ".endm",
    ".irp vector,0,1,2,3,4,5,6,7,9,15,16,18,19,20,22,23,24,25,26,27,28,31",
    "exception \\vector",
    ".endr",
    ".irp vector,8,10,11,12,13,14,17,21,29,30",
    "exception \\vector, 1",
    ".endr",
    "unexpected_interrupt:",
    "push 0",
    "push 256",
    "jmp exception_common",
    "unexpected_irq_23:",
    "push 0",
    "push 0x23",
    "jmp exception_common",
);

#[cfg(target_arch = "x86_64")]
global_asm!(
    "spurious_interrupt:",
    "iretq",
    "load_gdt:",
    "lgdt [rdi]",
    "push rsi",
    "lea rax, [rip + 2f]",
    "push rax",
    "retfq",
    "2:",
    "mov ds, dx",
    "mov es, dx",
    "mov ss, dx",
    "ret",
    "exception_common:",
    "cmp qword ptr [rsp], 18",
    "je 3f",
    "test byte ptr [rsp + 24], 3",
    "jnz process_exception_trap",
    "3:",
    "mov rdi, rsp",
    "cld",
    "pushfq",
    "and qword ptr [rsp], -262145",
    "popfq",
    "and rsp, -16",
    "call kernel_exception",
    ".macro irq_entry entry, handler",
    "\\entry:",
    "push rax",
    "push rcx",
    "push rdx",
    "push rsi",
    "push rdi",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "push rbx",
    "mov rbx, rsp",
    "and rsp, -16",
    "cld",
    "pushfq",
    "and qword ptr [rsp], -262145",
    "popfq",
    "call \\handler",
    "mov rsp, rbx",
    "pop rbx",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rdi",
    "pop rsi",
    "pop rdx",
    "pop rcx",
    "pop rax",
    "iretq",
    ".endm",
    "irq_entry keyboard_interrupt, keyboard_irq",
    "irq_entry nmi_interrupt, nmi_irq",
    "irq_entry mouse_interrupt, mouse_irq",
    "irq_entry pic_irq7_interrupt, pic_irq7",
    "irq_entry pic_irq15_interrupt, pic_irq15",
    "timer_interrupt:",
    "test byte ptr [rsp + 8], 3",
    "jnz process_timer_trap",
    "jmp timer_kernel_interrupt",
    "irq_entry timer_kernel_interrupt, timer_irq",
    ".pushsection .rodata",
    ".balign 8",
    "exception_entries:",
    ".irp vector,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31",
    ".quad exception_\\vector",
    ".endr",
    ".popsection",
);

#[cfg(target_arch = "x86")]
global_asm!(
    ".global double_fault_task",
    "double_fault_task:",
    "push 8",
    "jmp exception_common",
    "spurious_interrupt:",
    "iretd",
    "load_gdt:",
    "mov eax, [esp + 4]",
    "mov edx, [esp + 12]",
    "lgdt [eax]",
    "push dword ptr [esp + 8]",
    "mov eax, offset gdt_loaded",
    "push eax",
    "retf",
    "gdt_loaded:",
    "mov ds, dx",
    "mov es, dx",
    "mov ss, dx",
    "ret",
    "exception_common:",
    "mov eax, esp",
    "cld",
    "and esp, -16",
    "sub esp, 12",
    "push eax",
    "call kernel_exception",
    ".macro irq_entry entry, handler",
    "\\entry:",
    "pushad",
    "mov ebx, esp",
    "and esp, -16",
    "cld",
    "call \\handler",
    "mov esp, ebx",
    "popad",
    "iretd",
    ".endm",
    "irq_entry keyboard_interrupt, keyboard_irq",
    "irq_entry nmi_interrupt, nmi_irq",
    "irq_entry mouse_interrupt, mouse_irq",
    "irq_entry pic_irq7_interrupt, pic_irq7",
    "irq_entry pic_irq15_interrupt, pic_irq15",
    "irq_entry timer_interrupt, timer_irq",
    ".pushsection .rodata",
    ".balign 4",
    "exception_entries:",
    ".irp vector,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31",
    ".long exception_\\vector",
    ".endr",
    ".popsection",
);
