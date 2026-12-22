//! HPET main counter used as a monotonic clock when firmware exposes it.
use crate::{firmware_mapping::Window, sync::SpinLock};
use core::ptr::{read_volatile, without_provenance, without_provenance_mut, write_volatile};

// Slots 0..=8 belong to the local and I/O APICs.
const MMIO_SLOT: usize = 9;
const CAPABILITIES: usize = 0;
const CONFIGURATION: usize = 0x10;
const MAIN_COUNTER: usize = 0xf0;

struct Hpet {
    base: usize,
    period_fs: u32,
    wide: bool,
    previous: u64,
    elapsed: u64,
    legacy: bool,
    idle: bool,
}

static HPET: SpinLock<Option<Hpet>> = SpinLock::new(None);
static IDLE_REPORTED: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

fn read64(base: usize, offset: usize) -> u64 {
    // The firmware supplies an aligned, uncached MMIO register block.
    unsafe { read_volatile(without_provenance::<u64>(base + offset)) }
}

fn write64(base: usize, offset: usize, value: u64) {
    unsafe { write_volatile(without_provenance_mut::<u64>(base + offset), value) }
}

fn counter(base: usize, wide: bool) -> u64 {
    if wide {
        read64(base, MAIN_COUNTER)
    } else {
        unsafe { read_volatile(without_provenance::<u32>(base + MAIN_COUNTER)) as u64 }
    }
}

pub fn initialize(window: &mut Window, physical: u64) -> bool {
    let Some(page) = window.map_persistent_mmio(MMIO_SLOT, physical & !0xfff) else {
        return false;
    };
    let base = page + (physical as usize & 0xfff);
    let caps = read64(base, CAPABILITIES);
    let period_fs = (caps >> 32) as u32;
    // The HPET specification limits a counter period to 100 ns.
    if caps & 0xff == 0 || period_fs == 0 || period_fs > 100_000_000 {
        return false;
    }
    let wide = caps & (1 << 13) != 0;
    let timers = ((caps >> 8) & 0x1f) as usize + 1;
    let config = read64(base, CONFIGURATION);
    write64(base, CONFIGURATION, config & !3);
    // The kernel uses PIT interrupts. Leave all HPET comparators disabled.
    for timer in 0..timers {
        let offset = 0x100 + timer * 0x20;
        let value = read64(base, offset);
        write64(base, offset, value & !(1 << 2));
    }
    write64(base, MAIN_COUNTER, 0);
    write64(base, CONFIGURATION, (config & !2) | 1);
    let initial = counter(base, wide);
    for _ in 0..100_000 {
        let current = counter(base, wide);
        if current != initial {
            *HPET.lock() = Some(Hpet {
                base,
                period_fs,
                wide,
                previous: initial,
                elapsed: 0,
                legacy: caps & (1 << 15) != 0,
                idle: false,
            });
            return true;
        }
        core::hint::spin_loop();
    }
    write64(base, CONFIGURATION, config & !1);
    false
}

/// Sample on every PIT tick as well as on reads, extending 32-bit counters
/// across rollover as long as the periodic interrupt remains operational.
pub fn sample() {
    let mut state = HPET.lock();
    if let Some(hpet) = state.as_mut() {
        let current = counter(hpet.base, hpet.wide);
        let delta = if hpet.wide {
            current.wrapping_sub(hpet.previous)
        } else {
            (current as u32).wrapping_sub(hpet.previous as u32) as u64
        };
        hpet.elapsed = hpet.elapsed.saturating_add(delta);
        hpet.previous = current;
    }
}

pub fn now_ns() -> Option<u64> {
    sample();
    let state = HPET.lock();
    let hpet = state.as_ref()?;
    Some(
        ((u128::from(hpet.elapsed) * u128::from(hpet.period_fs)) / 1_000_000)
            .min(u128::from(u64::MAX)) as u64,
    )
}

pub fn resolution_ns() -> Option<u64> {
    let state = HPET.lock();
    Some(u64::from(state.as_ref()?.period_fs).div_ceil(1_000_000))
}

/// Temporarily route HPET timer 0 to IRQ0 for a one-shot idle wakeup.
/// With no deadline, external interrupts alone wake the processor.
pub fn begin_idle(deadline_ns: Option<u64>) -> bool {
    let mut state = HPET.lock();
    let Some(hpet) = state.as_mut() else {
        return false;
    };
    if !hpet.legacy || hpet.idle {
        return false;
    }
    const TIMER0: usize = 0x100;
    const COMPARATOR0: usize = 0x108;
    let timer = read64(hpet.base, TIMER0);
    // Edge-triggered, one-shot, no FSB delivery or explicit route.
    let timer =
        timer & !((1 << 1) | (1 << 2) | (1 << 3) | (1 << 6) | (1 << 8) | (0x1f << 9) | (1 << 14));
    write64(hpet.base, TIMER0, timer);
    write64(
        hpet.base,
        CONFIGURATION,
        read64(hpet.base, CONFIGURATION) | 2,
    );
    // A 32-bit main counter needs periodic sampling even without a deadline.
    if deadline_ns.is_some() || !hpet.wide {
        let deadline = deadline_ns.unwrap_or(u64::MAX);
        let current = counter(hpet.base, hpet.wide);
        let now = ((u128::from(hpet.elapsed.saturating_add(if hpet.wide {
            current.wrapping_sub(hpet.previous)
        } else {
            (current as u32).wrapping_sub(hpet.previous as u32) as u64
        })) * u128::from(hpet.period_fs))
            / 1_000_000) as u64;
        let ns = deadline.saturating_sub(now).max(1);
        let minimum = (1_000_000_000_000u128 / u128::from(hpet.period_fs)).clamp(32, 0x7fff_ffff);
        let ticks = (u128::from(ns) * 1_000_000)
            .div_ceil(u128::from(hpet.period_fs))
            .clamp(minimum, 0x7fff_ffff) as u64;
        let comparator = current.wrapping_add(ticks);
        write64(
            hpet.base,
            COMPARATOR0,
            if hpet.wide {
                comparator
            } else {
                comparator as u32 as u64
            },
        );
        write64(hpet.base, TIMER0, timer | (1 << 2));
        let after = counter(hpet.base, hpet.wide);
        let elapsed = if hpet.wide {
            after.wrapping_sub(current)
        } else {
            (after as u32).wrapping_sub(current as u32) as u64
        };
        if elapsed >= ticks {
            let retry = after.wrapping_add(minimum as u64);
            write64(
                hpet.base,
                COMPARATOR0,
                if hpet.wide {
                    retry
                } else {
                    retry as u32 as u64
                },
            );
        }
    }
    hpet.idle = true;
    let bit = if deadline_ns.is_some() { 1 } else { 2 };
    if IDLE_REPORTED.fetch_or(bit, core::sync::atomic::Ordering::Relaxed) & bit == 0 {
        crate::serial_line(if deadline_ns.is_some() {
            "AUNIVRA: TICKLESS_IDLE_DEADLINE"
        } else {
            "AUNIVRA: TICKLESS_IDLE_INTERRUPT"
        });
    }
    true
}

/// Restore the periodic PIT route before returning to runnable work.
pub fn end_idle() {
    let mut state = HPET.lock();
    let Some(hpet) = state.as_mut() else {
        return;
    };
    if !hpet.idle {
        return;
    }
    write64(hpet.base, 0x100, read64(hpet.base, 0x100) & !(1 << 2));
    write64(
        hpet.base,
        CONFIGURATION,
        read64(hpet.base, CONFIGURATION) & !2,
    );
    hpet.idle = false;
}
