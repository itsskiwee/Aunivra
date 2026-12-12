//! No allocation or libc. The interrupt preserves every register except EAX.
use crate::{Result, call};
use core::{arch::asm, ffi::CStr};

fn invoke(number: u32, a: usize, b: usize, c: usize, d: usize) -> i32 {
    let result: i32;
    unsafe {
        asm!("int 0x30", inlateout("eax") number => result, in("ecx") a,
            in("edx") b, in("edi") c, in("ebx") d, options(nostack));
    }
    result
}

fn count(value: i32) -> Result<usize> {
    if value < 0 {
        Err(value)
    } else {
        Ok(value as usize)
    }
}

pub fn exit(status: u8) -> ! {
    invoke(call::EXIT, status as usize, 0, 0, 0);
    unsafe { asm!("ud2", options(noreturn)) }
}

pub fn write(bytes: &[u8]) -> Result<usize> {
    count(invoke(
        call::WRITE,
        bytes.as_ptr() as usize,
        bytes.len(),
        0,
        0,
    ))
}

/// Returns None when polling and no key is available. Ctrl+C ends the process.
pub fn key(wait: bool) -> Result<Option<u8>> {
    let value = count(invoke(call::KEY, wait as usize, 0, 0, 0))?;
    Ok((value != 0).then_some(value as u8))
}

fn file(number: u32, name: &[u8], buffer: usize, size: usize) -> Result<usize> {
    count(invoke(
        number,
        name.as_ptr() as usize,
        name.len(),
        buffer,
        size,
    ))
}

pub fn read(name: &[u8], output: &mut [u8]) -> Result<usize> {
    file(call::READ, name, output.as_mut_ptr() as usize, output.len())
}

pub fn list(directory: &[u8], output: &mut [u8]) -> Result<usize> {
    file(
        call::LIST,
        directory,
        output.as_mut_ptr() as usize,
        output.len(),
    )
}

pub fn save(name: &[u8], bytes: &[u8]) -> Result<usize> {
    file(call::SAVE, name, bytes.as_ptr() as usize, bytes.len())
}

pub fn remove(name: &[u8]) -> Result<usize> {
    file(call::REMOVE, name, 0, 0)
}

/// Set the number of extra pages after this binary's initialized data and BSS.
/// Returns the base of the region. New pages are zeroed.
/// # Safety
/// Drop all pointers and references into pages before releasing them.
pub unsafe fn pages(n: usize) -> Result<*mut u8> {
    count(invoke(call::PAGES, n, 0, 0, 0)).map(|base| base as *mut u8)
}

/// Replace this process with another ELF. Invalid requests return an error.
/// A bad image discovered after replacement terminates at the kernel prompt.
pub fn exec(command: &[u8]) -> Result<usize> {
    count(invoke(
        call::EXEC,
        command.as_ptr() as usize,
        command.len(),
        0,
        0,
    ))
}

pub fn ticks() -> u32 {
    invoke(call::TICKS, 0, 0, 0, 0) as u32
}

pub fn sleep(ticks: u32) -> Result<usize> {
    count(invoke(call::SLEEP, ticks as usize, 0, 0, 0))
}

pub struct Args<'a>(&'a [*const u8]);

impl<'a> Args<'a> {
    /// # Safety
    /// Use only the entry stack supplied by the Aunivra loader. Each pointer
    /// must reference an immutable, NUL-terminated string for the whole call.
    pub unsafe fn from_raw(argc: usize, argv: *const *const u8) -> Self {
        Self(unsafe { core::slice::from_raw_parts(argv, argc) })
    }

    pub fn get(&self, index: usize) -> Option<&[u8]> {
        let p = *self.0.get(index)?;
        Some(unsafe { CStr::from_ptr(p.cast()) }.to_bytes())
    }
}

/// Supply a function taking Args and returning an 8-bit exit status.
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        #[unsafe(no_mangle)]
        unsafe extern "C" fn _start(argc: usize, argv: *const *const u8) -> ! {
            let args = unsafe { $crate::user::Args::from_raw(argc, argv) };
            $crate::user::exit($main(args))
        }

        #[panic_handler]
        fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
            $crate::user::exit(101)
        }
    };
}

/// Start a child ELF. Only the terminal owner can manage child IDs.
pub fn spawn(command: &[u8]) -> Result<usize> {
    file(call::SPAWN, command, 0, 0)
}

/// Queue a nonzero key. FULL means the previous key has not been read.
pub fn send(id: usize, key: u8) -> Result<usize> {
    count(invoke(call::SEND, id, key as usize, 0, 0))
}

/// Drain a child's terminal output. Zero means idle, MISSING means closed.
pub fn receive(id: usize, out: &mut [u8]) -> Result<usize> {
    count(invoke(
        call::RECEIVE,
        id,
        0,
        out.as_mut_ptr() as usize,
        out.len(),
    ))
}

pub fn close(id: usize) -> Result<usize> {
    count(invoke(call::CLOSE, id, 0, 0, 0))
}
