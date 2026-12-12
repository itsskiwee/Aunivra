//! Aunivra i686 application ABI v1. Shared by the loader and no_std applications.
#![no_std]

const _: &str = include_str!("../user.ld");

pub mod call {
    pub const EXIT: u32 = 0;
    pub const WRITE: u32 = 1;
    pub const KEY: u32 = 2;
    pub const READ: u32 = 3;
    pub const SAVE: u32 = 4;
    pub const REMOVE: u32 = 5;
    pub const LIST: u32 = 6;
    pub const PAGES: u32 = 7;
    pub const TICKS: u32 = 8;
    pub const SLEEP: u32 = 9;
    pub const EXEC: u32 = 10;
    pub const SPAWN: u32 = 11;
    pub const SEND: u32 = 12;
    pub const RECEIVE: u32 = 13;
    pub const CLOSE: u32 = 14;
}

pub mod error {
    pub const INVALID: i32 = -1;
    pub const POINTER: i32 = -2;
    pub const MISSING: i32 = -3;
    pub const IO: i32 = -4;
    pub const FULL: i32 = -5;
    pub const READ_ONLY: i32 = -6;
    pub const TOO_BIG: i32 = -7;
    pub const CORRUPT: i32 = -8;
    pub const UNKNOWN: i32 = -9;
    pub const NO_DEVICE: i32 = -10;
    pub const TIMEOUT: i32 = -11;
}

pub const PAGE: usize = 4096;
pub const MAX_ARGS: usize = 12;
pub const MAX_PATH: usize = 37;
pub type Result<T> = core::result::Result<T, i32>;

#[cfg(target_arch = "x86")]
pub mod user;
