//! Polled primary IDE, 512-byte sectors. The boot master is always read-only.
use crate::{inb, outb, timer};
use aunivra_tiny_abi::{Result, error::*};
use core::arch::asm;

pub type Sector = [u8; 512];
pub const DATA_SECTORS: u32 = 256;
const STATUS: u16 = 0x1f7;

#[derive(Clone, Copy)]
pub enum Disk {
    Boot = 0,
    Data = 0x10,
}

fn delay() {
    for _ in 0..4 {
        unsafe {
            inb(0x3f6);
        }
    }
}

// Wait for DRQ before transferring and for its deassertion after the transfer.
fn wait(data: bool) -> Result<()> {
    delay();
    // A fast CPU can finish a fixed poll budget before a slow write completes.
    // Poll briefly for normal PIO, then yield until the next 100 Hz timer IRQ.
    let start = timer::ticks();
    loop {
        for _ in 0..2048 {
            let status = unsafe { inb(STATUS) };
            if status == 0 || status == 0xff {
                return Err(NO_DEVICE);
            }
            if status & 0x80 != 0 {
                continue;
            }
            if status & 0x21 != 0 {
                return Err(IO);
            }
            if (status & 8 != 0) == data {
                return Ok(());
            }
        }
        if timer::ticks().wrapping_sub(start) >= 30 * timer::TICKS_PER_SECOND {
            return Err(TIMEOUT);
        }
        // Disk requests only run in the foreground with IRQ0 enabled.
        unsafe { asm!("hlt", options(nomem, nostack)) };
    }
}

impl Disk {
    fn command(self, lba: u32, op: u8) -> Result<()> {
        if lba >= 1 << 28 {
            return Err(INVALID);
        }
        // Do not issue a new command over a timed-out transfer.
        let status = unsafe { inb(STATUS) };
        if status != 0xff && status & 0x88 != 0 {
            return Err(IO);
        }
        let identify = op == 0xec;
        let mode = if identify { 0xa0 } else { 0xe0 };
        unsafe {
            outb(0x1f6, mode | self as u8 | (lba >> 24) as u8);
            delay();
            outb(0x1f2, u8::from(!identify));
            outb(0x1f3, lba as u8);
            outb(0x1f4, (lba >> 8) as u8);
            outb(0x1f5, (lba >> 16) as u8);
            outb(STATUS, op);
        }
        wait(true)
    }

    pub fn identify(self, sector: &mut Sector) -> Result<u32> {
        self.command(0, 0xec)?;
        receive(sector)?;
        let word = |i: usize| u16::from_le_bytes([sector[2 * i], sector[2 * i + 1]]);
        // LBA support and no extended logical sector size.
        if word(49) & 0x200 == 0 || word(106) & 0xd000 == 0x5000 {
            return Err(IO);
        }
        Ok(((u32::from(word(61)) << 16) | u32::from(word(60))).min(1 << 28))
    }

    pub fn read(self, lba: u32, sector: &mut Sector) -> Result<()> {
        self.command(lba, 0x20)?;
        receive(sector)
    }
}

fn receive(sector: &mut Sector) -> Result<()> {
    // Exactly 256 words. DS and ES are flat and the kernel keeps DF clear.
    unsafe {
        asm!("rep insw", in("dx") 0x1f0u16, inout("ecx") 256u32 => _,
            inout("edi") sector.as_mut_ptr() => _, options(nostack, preserves_flags));
    }
    wait(false)
}

/// The caller mounts a checksummed data disk before any write. No master
/// address or arbitrary port is accepted by this API.
pub fn write_data(lba: u32, sector: &Sector) -> Result<()> {
    if lba >= DATA_SECTORS {
        return Err(INVALID);
    }
    Disk::Data.command(lba, 0x30)?;
    unsafe {
        // LLVM reserves ESI in some i686 functions. Preserve it locally.
        asm!("push esi", "mov esi, {source}", "rep outsw", "pop esi",
            source = in(reg) sector.as_ptr(), in("dx") 0x1f0u16, inout("ecx") 256u32 => _,
            options(preserves_flags));
    }
    wait(false)
}

pub fn flush_data() -> Result<()> {
    // Only called immediately after successful data-slave writes.
    unsafe {
        outb(STATUS, 0xe7);
    }
    wait(false)
}
