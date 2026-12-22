//! Bounded kernel-only security event history. Records contain no pointers or
//! user buffers. Unprivileged programs cannot read or modify this history.
use crate::sync::SpinLock;

const CAPACITY: usize = 128;
const PER_SECOND: u32 = 8;
const KINDS: usize = 6;

#[derive(Clone, Copy)]
#[repr(u64)]
pub enum Event {
    Boot = 0,
    InvalidSyscall = 1,
    PermissionDenied = 2,
    InvalidUserBuffer = 3,
    UserFault = 4,
    InvalidReturn = 5,
}

struct Audit {
    records: [[u64; 6]; CAPACITY],
    next: u64,
    second: u64,
    counts: [u32; KINDS],
    suppressed: [u64; KINDS],
}

static AUDIT: SpinLock<Audit> = SpinLock::new(Audit {
    records: [[0; 6]; CAPACITY],
    next: 1,
    second: 0,
    counts: [0; KINDS],
    suppressed: [0; KINDS],
});

/// `detail` must be a bounded code such as a syscall number or vector.
pub fn record(kind: Event, pid: u64, detail: u64) {
    let tick = crate::timer::ticks();
    let mut audit = AUDIT.lock();
    let second = tick / crate::timer::TICKS_PER_SECOND;
    if second != audit.second {
        audit.second = second;
        audit.counts.fill(0);
    }
    let k = kind as usize;
    if audit.counts[k] >= PER_SECOND || audit.next == u64::MAX {
        audit.suppressed[k] = audit.suppressed[k].saturating_add(1);
        return;
    }
    audit.counts[k] += 1;
    let sequence = audit.next;
    let slot = ((sequence - 1) % CAPACITY as u64) as usize;
    audit.records[slot] = [sequence, tick, k as u64, pid, detail, audit.suppressed[k]];
    audit.suppressed[k] = 0;
    audit.next += 1;
}

/// Return the next available record at or after the requested sequence.
/// Sequence zero starts at the oldest retained record.
pub fn read(sequence: u64) -> Option<[u64; 6]> {
    let audit = AUDIT.lock();
    let oldest = audit.next.saturating_sub(CAPACITY as u64).max(1);
    let sequence = sequence.max(oldest);
    if sequence >= audit.next { return None; }
    Some(audit.records[((sequence - 1) % CAPACITY as u64) as usize])
}
