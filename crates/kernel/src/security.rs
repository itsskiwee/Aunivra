//! Optional CPU protections and hardware random generation.
use crate::sync::SpinLock;
use core::arch::{asm, x86_64::__cpuid, x86_64::__cpuid_count};

const RDRAND: u64 = 1;
const SMEP: u64 = 2;
const SMAP: u64 = 4;

struct Security {
    features: u64,
    previous: Option<u64>,
    failed: bool,
}

static SECURITY: SpinLock<Security> = SpinLock::new(Security {
    features: 0,
    previous: None,
    failed: false,
});

/// Run once on the boot CPU before entering userspace.
pub fn initialize() {
    let mut features = 0;
    if __cpuid(1).ecx & (1 << 30) != 0 {
        features |= RDRAND;
    }
    if __cpuid(0).eax >= 7 {
        let ebx = __cpuid_count(7, 0).ebx;
        let mut cr4: u64;
        unsafe {
            asm!("mov {}, cr4", out(reg) cr4, options(nostack, preserves_flags));
        }
        if ebx & (1 << 7) != 0 {
            cr4 |= 1 << 20;
            features |= SMEP;
        }
        if ebx & (1 << 20) != 0 {
            cr4 |= 1 << 21;
            features |= SMAP;
        }
        unsafe {
            asm!("mov cr4, {}", in(reg) cr4, options(nostack, preserves_flags));
        }
    }
    SECURITY.lock().features = features;
}

pub fn features() -> u64 {
    SECURITY.lock().features
}

/// Use the CPU random source only. Failure leaves the caller's buffer unchanged.
pub fn random(output: &mut [u8]) -> Option<()> {
    if output.len() > 256 {
        return None;
    }
    let mut state = SECURITY.lock();
    if state.features & RDRAND == 0 || state.failed {
        return None;
    }
    let mut temporary = [0u8; 256];
    for chunk in temporary[..output.len()].chunks_mut(8) {
        let mut value = 0u64;
        let mut ready = 0u8;
        for _ in 0..10 {
            unsafe {
                asm!("rdrand {value}", "setc {ready}", value = out(reg) value,
                ready = out(reg_byte) ready, options(nomem, nostack));
            }
            if ready != 0 {
                break;
            }
        }
        if ready == 0 {
            return None;
        }
        if value == 0 || state.previous == Some(value) {
            state.failed = true;
            return None;
        }
        state.previous = Some(value);
        chunk.copy_from_slice(&value.to_le_bytes()[..chunk.len()]);
    }
    output.copy_from_slice(&temporary[..output.len()]);
    Some(())
}
