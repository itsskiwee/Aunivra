//! Read the PC CMOS clock once at boot and advance it with the monotonic clock.
//! Firmware must keep the RTC in UTC for Unix timestamps to be accurate.
use crate::sync::SpinLock;
use aunivra_x86_io::{inb, outb};

static ORIGIN: SpinLock<Option<(u64, u64)>> = SpinLock::new(None);

fn register(index: u8) -> u8 {
    // Keep NMI enabled while selecting a CMOS register.
    unsafe {
        outb(0x70, index);
        inb(0x71)
    }
}

fn read_clock() -> Option<[u8; 7]> {
    if register(0x0a) & 0x80 != 0 {
        return None;
    }
    let values = [
        register(0),
        register(2),
        register(4),
        register(7),
        register(8),
        register(9),
        register(0x0b),
    ];
    (register(0x0a) & 0x80 == 0).then_some(values)
}

fn decode(raw: [u8; 7]) -> Option<u64> {
    let [second, minute, hour, day, month, year, status] = raw;
    let binary = status & 4 != 0;
    let convert = |n: u8| -> Option<u32> {
        if binary {
            Some(u32::from(n))
        } else if n & 15 <= 9 && n >> 4 <= 9 {
            Some(u32::from(n >> 4) * 10 + u32::from(n & 15))
        } else {
            None
        }
    };
    let pm = hour & 0x80 != 0;
    let mut hour = convert(hour & 0x7f)?;
    if status & 2 == 0 {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + if pm { 12 } else { 0 };
    }
    let (second, minute, day, month, year) = (
        convert(second)?,
        convert(minute)?,
        convert(day)?,
        convert(month)?,
        convert(year)?,
    );
    if second >= 60 || minute >= 60 || hour >= 24 || !(1..=12).contains(&month) || year > 99 {
        return None;
    }
    // The legacy CMOS year has no portable century register. Use the 1970–2069 window.
    let year = if year >= 70 { 1900 + year } else { 2000 + year };
    let leap = |y: u32| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let months = [
        31,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day == 0 || day > months[month as usize - 1] {
        return None;
    }
    let days: u64 = (1970..year)
        .map(|y| if leap(y) { 366u64 } else { 365 })
        .sum::<u64>()
        + months[..month as usize - 1]
            .iter()
            .map(|&n| u64::from(n))
            .sum::<u64>()
        + u64::from(day - 1);
    days.checked_mul(86400)?
        .checked_add(u64::from(hour * 3600 + minute * 60 + second))?
        .checked_mul(1_000_000_000)
}

pub fn initialize() -> bool {
    for _ in 0..100_000 {
        if let Some(first) = read_clock()
            && read_clock() == Some(first)
        {
            if let Some(epoch) = decode(first) {
                *ORIGIN.lock() = Some((epoch, crate::timer::monotonic_ns()));
                return true;
            }
            return false;
        }
        core::hint::spin_loop();
    }
    false
}

pub fn unix_ns() -> Option<u64> {
    let (epoch, start) = (*ORIGIN.lock())?;
    epoch.checked_add(crate::timer::monotonic_ns().saturating_sub(start))
}
