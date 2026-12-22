//! x86-64 user context and privilege-transition frames.
use core::arch::{asm, global_asm, x86_64::__cpuid};

pub const SYSCALL: u64 = 256;
pub const TIMER: u64 = 257;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub rbp: u64,
    pub rbx: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rax: u64,
    pub vector: u64,
    pub error: u64,
    pub rip: u64,
    pub cs: u64,
    pub flags: u64,
    pub rsp: u64,
    pub ss: u64,
}

impl Frame {
    pub fn user(entry: usize, stack: usize, argument: usize) -> Self {
        Self {
            rip: entry as u64,
            rsp: stack as u64,
            rdi: argument as u64,
            cs: 0x2b,
            ss: 0x33,
            flags: 0x202,
            ..Self::default()
        }
    }

    /// Only architectural user state may be restored by IRET. In particular,
    /// IOPL, NT, VM, RF, TF and AC are never restored from a saved frame.
    pub fn prepare_user_return(&mut self, space: &crate::process_vm::AddressSpace) -> bool {
        const USER_FLAGS: u64 = (1 << 0) | (1 << 2) | (1 << 4) | (1 << 6)
            | (1 << 7) | (1 << 10) | (1 << 11);
        if self.cs != 0x2b || self.ss != 0x33
            || !space.executable(self.rip as usize)
            || self.rsp == 0 || !space.valid(self.rsp as usize - 1, 1, true)
        {
            return false;
        }
        self.flags = (self.flags & USER_FLAGS) | 0x202;
        true
    }
}

// Standard XSAVE layout for x87, SSE and AVX. The AVX component is checked
// before enabling it. FXSAVE is used on machines without usable XSAVE.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct ExtendedState([u8; 832]);

impl ExtendedState {
    pub fn initial() -> Self {
        let mut state = Self([0; 832]);
        state.0[0..2].copy_from_slice(&0x037fu16.to_le_bytes());
        state.0[24..28].copy_from_slice(&0x1f80u32.to_le_bytes());
        state
    }
}

static mut AVX: bool = false;

pub fn initialize_extended_state() {
    let features = __cpuid(1);
    let avx = features.ecx & ((1 << 26) | (1 << 28)) == (1 << 26) | (1 << 28)
        && __cpuid(0).eax >= 0xd
        && __cpuid(0xd).eax & 7 == 7
        && {
            let component = core::arch::x86_64::__cpuid_count(0xd, 2);
            component.eax != 0
                && component.ebx >= 576
                && component
                    .ebx
                    .checked_add(component.eax)
                    .is_some_and(|n| n <= 832)
        };
    unsafe {
        let mut cr0: u64;
        let mut cr4: u64;
        asm!("mov {}, cr0", out(reg) cr0, options(nostack));
        cr0 = (cr0 & !((1 << 2) | (1 << 3))) | (1 << 1) | (1 << 5);
        asm!("mov cr0, {}", in(reg) cr0, options(nostack));
        asm!("mov {}, cr4", out(reg) cr4, options(nostack));
        cr4 |= (1 << 9) | (1 << 10);
        if avx {
            cr4 |= 1 << 18;
        }
        asm!("mov cr4, {}", in(reg) cr4, options(nostack));
        if avx {
            asm!("xsetbv", in("ecx") 0u32, in("eax") 7u32, in("edx") 0u32, options(nostack));
        }
        AVX = avx;
    }
}

pub fn save_extended(state: &mut ExtendedState) {
    unsafe {
        if AVX {
            asm!("xsave64 [{}]", in(reg) state.0.as_mut_ptr(), in("eax") 7u32,
                in("edx") 0u32, options(nostack));
        } else {
            asm!("fxsave64 [{}]", in(reg) state.0.as_mut_ptr(), options(nostack));
        }
    }
}

pub fn restore_extended(state: &ExtendedState) {
    unsafe {
        if AVX {
            asm!("xrstor64 [{}]", in(reg) state.0.as_ptr(), in("eax") 7u32,
                in("edx") 0u32, options(nostack));
        } else {
            asm!("fxrstor64 [{}]", in(reg) state.0.as_ptr(), options(nostack));
        }
    }
}

unsafe extern "C" {
    fn process_enter(frame: *const Frame, root: u64, kernel_root: u64) -> *const Frame;
    fn process_syscall_trap();
}

pub fn syscall_entry() -> usize {
    process_syscall_trap as *const () as usize
}

pub unsafe fn enter(frame: &Frame, root: u64, kernel_root: u64) -> Frame {
    let trapped = unsafe { process_enter(frame, root, kernel_root) };
    // The trap frame is on this thread's kernel stack, which remains mapped
    // until the scheduler has copied it and finished handling the trap.
    unsafe { trapped.read() }
}

global_asm!(
    ".pushsection .bss",
    ".balign 8",
    "process_return_rsp: .quad 0",
    "process_kernel_root: .quad 0",
    ".popsection",
    ".global process_enter",
    ".global process_syscall_trap",
    ".global process_timer_trap",
    ".global process_exception_trap",
    "process_enter:",
    "pushfq",
    "cli",
    "push rbx",
    "push rbp",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "mov [rip + process_return_rsp], rsp",
    "mov [rip + process_kernel_root], rdx",
    "mov cr3, rsi",
    "mov rsp, rdi",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbp",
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
    "add rsp, 16",
    "iretq",
    "process_syscall_trap:",
    "push 0",
    "push 256",
    "jmp process_trap_common",
    "process_timer_trap:",
    "push 0",
    "push 257",
    "jmp process_trap_common",
    // Exception stubs already placed vector and error above the IRET frame.
    "process_exception_trap:",
    "process_trap_common:",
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
    "push rbp",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "cld",
    "pushfq",
    "and qword ptr [rsp], -262145",
    "popfq",
    "mov rax, rsp",
    "mov rcx, [rip + process_kernel_root]",
    "mov cr3, rcx",
    "mov rsp, [rip + process_return_rsp]",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbp",
    "pop rbx",
    "popfq",
    "ret",
);
