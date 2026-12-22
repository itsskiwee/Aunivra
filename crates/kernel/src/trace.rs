//! Bounded, opt-in kernel tracing and interrupt counters.
use core::sync::atomic::{AtomicU64, Ordering};
use crate::sync::SpinLock;

const CAPACITY: usize = 128;
pub const SYSCALL: u64 = 1;
pub const DISPATCH: u64 = 2;
static MASK: AtomicU64 = AtomicU64::new(0);
static INTERRUPTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

struct History {
    next: u64,
    records: [[u64; 5]; CAPACITY],
}

static HISTORY: SpinLock<History> = SpinLock::new(History {
    next: 1,
    records: [[0; 5]; CAPACITY],
});

/// A nonzero mask starts a fresh trace. Disabling preserves its records.
pub fn configure(mask: u64) -> bool {
    if mask & !(SYSCALL | DISPATCH) != 0 { return false; }
    MASK.store(0, Ordering::Release);
    if mask != 0 {
        let mut history = HISTORY.lock();
        history.next = 1;
        MASK.store(mask, Ordering::Release);
    }
    true
}

pub fn record(kind: u64, pid: u64, value: u64) {
    if MASK.load(Ordering::Acquire) & kind == 0 { return; }
    let mut history = HISTORY.lock();
    if MASK.load(Ordering::Acquire) & kind == 0 || history.next == u64::MAX { return; }
    let sequence = history.next;
    let slot = ((sequence - 1) % CAPACITY as u64) as usize;
    history.records[slot] = [sequence, crate::timer::ticks(), kind, pid, value];
    history.next += 1;
}

pub fn read(sequence: u64) -> Option<[u64; 5]> {
    let history = HISTORY.lock();
    let sequence = sequence.max(history.next.saturating_sub(CAPACITY as u64).max(1));
    (sequence < history.next).then(|| history.records[((sequence - 1) % CAPACITY as u64) as usize])
}

// Called from interrupt handlers, including the NMI handler.
pub fn interrupt(index: usize) {
    INTERRUPTS[index].fetch_add(1, Ordering::Relaxed);
}

/// Timer, keyboard, mouse and NMI interrupt counts.
pub fn interrupt_statistics() -> [u64; 4] {
    core::array::from_fn(|i| INTERRUPTS[i].load(Ordering::Relaxed))
}
