use core::arch::asm;

pub const TSS_SELECTOR: u16 = 0x18;
#[cfg(target_arch = "x86")]
pub const DOUBLE_FAULT_SELECTOR: u16 = 0x20;

const TSS_SIZE: usize = 104;

#[repr(align(16))]
struct EmergencyStack {
    _bytes: [u8; 4096],
}

static mut DOUBLE_FAULT_STACK: EmergencyStack = EmergencyStack { _bytes: [0; 4096] };
#[cfg(target_arch = "x86_64")]
static mut NMI_STACK: EmergencyStack = EmergencyStack { _bytes: [0; 4096] };
static mut CURRENT_TSS: [u8; TSS_SIZE] = [0; TSS_SIZE];
#[cfg(target_arch = "x86")]
static mut DOUBLE_FAULT_TSS: [u8; TSS_SIZE] = [0; TSS_SIZE];

pub fn descriptors() -> [u64; 2] {
    let current = (&raw mut CURRENT_TSS).cast::<u8>();
    let stack = (&raw mut DOUBLE_FAULT_STACK)
        .cast::<u8>()
        .wrapping_add(4096);
    // The boot CPU owns the TSS objects. Offset 102 places the I/O permission
    // bitmap outside the descriptor limit.
    unsafe {
        current
            .add(102)
            .cast::<u16>()
            .write_unaligned(TSS_SIZE as u16)
    };
    let low = descriptor(current.addr());

    #[cfg(target_arch = "x86_64")]
    {
        // A long-mode TSS uses two GDT entries. IST1 starts at byte 36.
        unsafe {
            current
                .add(36)
                .cast::<usize>()
                .write_unaligned(stack.addr());
            // IST2 gives NMIs an independent stack even during a stack switch.
            current.add(44).cast::<usize>().write_unaligned(
                (&raw mut NMI_STACK).cast::<u8>().addr() + 4096,
            );
        };
        [low, (current.addr() >> 32) as u64]
    }

    #[cfg(target_arch = "x86")]
    {
        unsafe extern "C" {
            fn double_fault_task();
        }
        let emergency = (&raw mut DOUBLE_FAULT_TSS).cast::<u8>();
        let cr3: u32;
        // The incoming task uses the same paging root, including after low
        // identity teardown. Its stack and handler are mapped in the kernel.
        unsafe {
            asm!("mov {root}, cr3", root = out(reg) cr3, options(nomem, nostack, preserves_flags));
            for (offset, value) in [
                (28, cr3),
                (32, double_fault_task as *const () as u32),
                (36, 2),
                (56, stack.addr() as u32),
                (72, 16),
                (76, 8),
                (80, 16),
                (84, 16),
                (88, 16),
                (92, 16),
            ] {
                emergency.add(offset).cast::<u32>().write_unaligned(value);
            }
            emergency
                .add(102)
                .cast::<u16>()
                .write_unaligned(TSS_SIZE as u16);
        }
        [low, descriptor(emergency.addr())]
    }
}

pub unsafe fn load() {
    // The installed GDT contains a writable, available TSS descriptor.
    unsafe {
        asm!("ltr {selector:x}", selector = in(reg) TSS_SELECTOR, options(nostack, preserves_flags))
    };
}

#[cfg(target_arch = "x86_64")]
pub fn set_kernel_stack(stack_top: usize) {
    // SAFETY: only the boot CPU updates RSP0, with interrupts disabled, just
    // before entering or returning from the single cooperative user process.
    unsafe {
        (&raw mut CURRENT_TSS)
            .cast::<u8>()
            .add(4)
            .cast::<usize>()
            .write_unaligned(stack_top)
    }
}

#[cfg(all(target_arch = "x86", feature = "diagnostic-addresses"))]
pub fn saved_instruction_pointer() -> usize {
    // A double-fault task switch saves EIP in the outgoing TSS.
    unsafe {
        (&raw const CURRENT_TSS)
            .cast::<u8>()
            .add(32)
            .cast::<usize>()
            .read_unaligned()
    }
}

fn descriptor(address: usize) -> u64 {
    let base = address as u64;
    (TSS_SIZE - 1) as u64 | ((base & 0xff_ffff) << 16) | (0x89 << 40) | ((base & 0xff00_0000) << 32)
}
