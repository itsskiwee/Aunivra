//! Per-process resource limits and scheduling statistics.
use crate::{syscall, ERROR};

pub const VIRTUAL_BYTES: u64 = 0;
pub const THREADS: u64 = 1;
pub const CHILDREN: u64 = 2;
pub const UNLIMITED: u64 = u64::MAX - 1;

pub fn limit(resource: u64) -> Option<u64> {
    let value = unsafe { syscall(71, resource, 0, 0, 0).0 };
    (value != ERROR).then_some(value)
}

/// Limits are inherited by children. Non-root callers can only lower them.
pub fn set_limit(resource: u64, value: u64) -> bool {
    unsafe { syscall(71, resource, value, 1, 0).0 == 0 }
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct ProcessStatistics {
    pub pid: u64,
    pub virtual_bytes: u64,
    pub owned_bytes: u64,
    /// Time in userspace and its entry/exit transitions.
    pub cpu_ns: u64,
    pub dispatches: u64,
    pub ready_wait_ns: u64,
    pub max_ready_wait_ns: u64,
    pub threads: u64,
    pub children: u64,
}

pub fn statistics() -> Option<ProcessStatistics> {
    let mut stats = ProcessStatistics::default();
    (unsafe { syscall(72, &mut stats as *mut _ as u64, 0, 0, 0).0 } == 0).then_some(stats)
}
