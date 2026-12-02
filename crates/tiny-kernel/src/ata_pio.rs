//! Bounded, polling ATA PIO access to the legacy primary-master device.
//! The driver is read-only and supports LBA28 sectors only.

use crate::{inb, inw, outb};

const DATA: u16 = 0x1f0;
const ERROR_FEATURES: u16 = 0x1f1;
const SECTOR_COUNT: u16 = 0x1f2;
const LBA_LOW: u16 = 0x1f3;
const LBA_MID: u16 = 0x1f4;
const LBA_HIGH: u16 = 0x1f5;
const DRIVE_HEAD: u16 = 0x1f6;
const STATUS_COMMAND: u16 = 0x1f7;
const ALT_STATUS_CONTROL: u16 = 0x3f6;

const STATUS_ERR: u8 = 0x01;
const STATUS_DRQ: u8 = 0x08;
const STATUS_DF: u8 = 0x20;
const STATUS_BSY: u8 = 0x80;
const POLL_LIMIT: u32 = 1_000_000;
const LBA28_MAX: u32 = 0x0fff_ffff;

#[derive(Clone, Copy)]
pub enum Error {
    NoDevice,
    Timeout,
    DeviceFault,
    DeviceError(u8),
    Unsupported,
    OutOfRange,
}

pub fn identify(words: &mut [u16; 256]) -> Result<u32, Error> {
    select_master();
    unsafe {
        outb(SECTOR_COUNT, 0);
        outb(LBA_LOW, 0);
        outb(LBA_MID, 0);
        outb(LBA_HIGH, 0);
        outb(STATUS_COMMAND, 0xec);
    }
    let status = unsafe { inb(STATUS_COMMAND) };
    if status == 0 || status == 0xff {
        return Err(Error::NoDevice);
    }
    let status = wait_not_busy()?;
    if status & STATUS_DRQ == 0 {
        return Err(Error::Unsupported);
    }
    read_words(words);
    let sectors = (u32::from(words[61]) << 16) | u32::from(words[60]);
    Ok(sectors.min(LBA28_MAX + 1))
}

pub fn read_sector(lba: u32, words: &mut [u16; 256]) -> Result<(), Error> {
    if lba > LBA28_MAX {
        return Err(Error::OutOfRange);
    }
    select_master();
    unsafe {
        outb(DRIVE_HEAD, 0xe0 | ((lba >> 24) as u8 & 0x0f));
        delay_400ns();
        outb(SECTOR_COUNT, 1);
        outb(LBA_LOW, lba as u8);
        outb(LBA_MID, (lba >> 8) as u8);
        outb(LBA_HIGH, (lba >> 16) as u8);
        outb(STATUS_COMMAND, 0x20);
    }
    let status = wait_not_busy()?;
    if status & STATUS_DRQ == 0 {
        return Err(device_status_error(status));
    }
    read_words(words);
    Ok(())
}

fn select_master() {
    unsafe {
        outb(DRIVE_HEAD, 0xa0);
        delay_400ns();
    }
}

fn delay_400ns() {
    unsafe {
        let _ = inb(ALT_STATUS_CONTROL);
        let _ = inb(ALT_STATUS_CONTROL);
        let _ = inb(ALT_STATUS_CONTROL);
        let _ = inb(ALT_STATUS_CONTROL);
    }
}

fn wait_not_busy() -> Result<u8, Error> {
    let mut remaining = POLL_LIMIT;
    while remaining != 0 {
        let status = unsafe { inb(STATUS_COMMAND) };
        if status == 0 || status == 0xff {
            return Err(Error::NoDevice);
        }
        if status & STATUS_BSY == 0 {
            return if status & (STATUS_ERR | STATUS_DF) == 0 {
                Ok(status)
            } else {
                Err(device_status_error(status))
            };
        }
        remaining -= 1;
    }
    Err(Error::Timeout)
}

fn device_status_error(status: u8) -> Error {
    if status & STATUS_DF != 0 {
        Error::DeviceFault
    } else {
        Error::DeviceError(unsafe { inb(ERROR_FEATURES) })
    }
}

fn read_words(words: &mut [u16; 256]) {
    for word in words {
        *word = unsafe { inw(DATA) };
    }
}
