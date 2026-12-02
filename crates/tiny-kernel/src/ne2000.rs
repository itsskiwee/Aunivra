//! Polling ISA NE2000/DP8390 Ethernet driver at the conventional 0x300 base.
//! Receive packets remain in the NIC ring until copied into a caller buffer.

use core::ptr;

use crate::{inb, inw, outb, outw};

const BASE: u16 = 0x300;
const DATA: u16 = BASE;
const RESET: u16 = BASE + 0x1f;
const COMMAND: u16 = BASE + 0x00;
const TX_START: u8 = 0x40;
const RX_START: u8 = 0x46;
const RX_STOP: u8 = 0x80;
const MAX_FRAME: usize = 1518;
const MIN_FRAME: usize = 60;
const POLL_LIMIT: u32 = 1_000_000;

#[derive(Clone, Copy)]
pub enum Error {
    NotFound,
    Timeout,
    InvalidFrame,
    CorruptRing,
    Hardware,
}

static mut INITIALIZED: bool = false;

pub fn initialize() -> Result<[u8; 6], Error> {
    unsafe {
        // Reset and wait for the DP8390 reset-complete bit.
        outb(RESET, inb(RESET));
        let mut remaining = POLL_LIMIT;
        while remaining != 0 && inb(BASE + 7) & 0x80 == 0 {
            remaining -= 1;
        }
        if remaining == 0 {
            return Err(Error::NotFound);
        }

        outb(COMMAND, 0x21); // stopped, page 0, no remote DMA
        outb(BASE + 0x0e, 0x49); // 16-bit transfers, 8-byte FIFO
        outb(BASE + 0x0a, 0);
        outb(BASE + 0x0b, 0);
        outb(BASE + 0x0c, 0x20); // monitor mode while setting up
        outb(BASE + 0x0d, 0x02); // internal loopback during setup
        outb(BASE + 0x04, TX_START);
        outb(BASE + 0x01, RX_START);
        outb(BASE + 0x02, RX_STOP);
        outb(BASE + 0x03, RX_START);
        outb(BASE + 0x07, 0xff); // clear pending status
        outb(BASE + 0x0f, 0); // polling mode; no device IRQs

        // The 16-bit NE2000 PROM repeats each address byte in adjacent lanes.
        let mut prom = [0u8; 32];
        remote_read(0, &mut prom)?;
        let mut mac = [0u8; 6];
        for index in 0..6 {
            let a = prom[index * 2];
            let b = prom[index * 2 + 1];
            if a != b {
                return Err(Error::NotFound);
            }
            mac[index] = a;
        }
        if mac == [0; 6] || mac == [0xff; 6] {
            return Err(Error::NotFound);
        }

        outb(COMMAND, 0x61); // stopped, page 1
        for (index, byte) in mac.iter().copied().enumerate() {
            outb(BASE + 1 + index as u16, byte);
        }
        outb(BASE + 7, RX_START + 1); // current receive page
        for register in 8..16 {
            outb(BASE + register, 0);
        }

        outb(COMMAND, 0x22); // start, page 0
        outb(BASE + 0x0d, 0); // normal transmit mode
        outb(BASE + 0x0c, 0x04); // accept broadcast; filter other traffic
        ptr::write_volatile(ptr::addr_of_mut!(INITIALIZED), true);
        Ok(mac)
    }
}

#[allow(dead_code)] // Raw Ethernet transmit API for the network layer.
pub fn send_frame(frame: &[u8]) -> Result<(), Error> {
    if !is_initialized() {
        return Err(Error::NotFound);
    }
    if frame.len() < 14 || frame.len() > MAX_FRAME {
        return Err(Error::InvalidFrame);
    }
    let transmit_len = frame.len().max(MIN_FRAME);
    unsafe {
        outb(COMMAND, 0x22);
        outb(BASE + 8, TX_START);
        outb(BASE + 9, 0);
        outb(BASE + 0x0a, transmit_len as u8);
        outb(BASE + 0x0b, (transmit_len >> 8) as u8);
        outb(COMMAND, 0x12); // start, remote DMA write

        let mut index = 0;
        while index < transmit_len {
            let low = frame.get(index).copied().unwrap_or(0);
            let high = frame.get(index + 1).copied().unwrap_or(0);
            outw(DATA, u16::from_le_bytes([low, high]));
            index += 2;
        }
        wait_remote_dma()?;

        outb(BASE + 4, TX_START);
        outb(BASE + 5, transmit_len as u8);
        outb(BASE + 6, (transmit_len >> 8) as u8);
        outb(BASE + 7, 0xff);
        outb(COMMAND, 0x26); // start transmit, no remote DMA

        let mut remaining = POLL_LIMIT;
        loop {
            let status = inb(BASE + 7);
            if status & 0x0a != 0 {
                outb(BASE + 7, status & 0x0a);
                return if status & 0x08 == 0 { Ok(()) } else { Err(Error::Hardware) };
            }
            if remaining == 0 {
                return Err(Error::Timeout);
            }
            remaining -= 1;
        }
    }
}

/// Copy one received Ethernet frame. Returns `Ok(None)` when the ring is empty.
pub fn receive_frame(buffer: &mut [u8; MAX_FRAME]) -> Result<Option<usize>, Error> {
    if !is_initialized() {
        return Err(Error::NotFound);
    }
    unsafe {
        outb(COMMAND, 0x62); // start, page 1
        let current = inb(BASE + 7);
        outb(COMMAND, 0x22); // start, page 0
        let boundary = inb(BASE + 3);
        if !(RX_START..RX_STOP).contains(&current)
            || !(RX_START..RX_STOP).contains(&boundary)
        {
            reset_receive_ring();
            return Err(Error::CorruptRing);
        }
        let page = ring_next(boundary);
        if page == current {
            return Ok(None);
        }

        let mut header = [0u8; 4];
        read_ring(u16::from(page) << 8, &mut header)?;
        let next_page = header[1];
        let count = u16::from_le_bytes([header[2], header[3]]) as usize;
        if count < 4 {
            reset_receive_ring();
            return Err(Error::CorruptRing);
        }
        let frame_len = count - 4;
        if !(RX_START..RX_STOP).contains(&next_page)
            || !(MIN_FRAME..=MAX_FRAME).contains(&frame_len)
        {
            reset_receive_ring();
            return Err(Error::CorruptRing);
        }
        let new_boundary = if next_page == RX_START { RX_STOP - 1 } else { next_page - 1 };
        if header[0] & 0x01 == 0 {
            outb(BASE + 3, new_boundary);
            return Err(Error::Hardware);
        }
        read_ring((u16::from(page) << 8) + 4, &mut buffer[..frame_len])?;
        outb(BASE + 3, new_boundary);
        Ok(Some(frame_len))
    }
}

fn is_initialized() -> bool {
    unsafe { ptr::read_volatile(ptr::addr_of!(INITIALIZED)) }
}

fn ring_next(page: u8) -> u8 {
    if page + 1 >= RX_STOP { RX_START } else { page + 1 }
}

fn read_ring(mut address: u16, mut bytes: &mut [u8]) -> Result<(), Error> {
    while !bytes.is_empty() {
        if address >= u16::from(RX_STOP) << 8 {
            address = u16::from(RX_START) << 8;
        }
        let ring_end = u16::from(RX_STOP) << 8;
        let chunk_len = bytes.len().min((ring_end - address) as usize);
        remote_read(address, &mut bytes[..chunk_len])?;
        address += chunk_len as u16;
        bytes = &mut bytes[chunk_len..];
    }
    Ok(())
}

fn remote_read(address: u16, bytes: &mut [u8]) -> Result<(), Error> {
    if bytes.len() > u16::MAX as usize {
        return Err(Error::InvalidFrame);
    }
    unsafe {
        outb(COMMAND, 0x22);
        outb(BASE + 8, address as u8);
        outb(BASE + 9, (address >> 8) as u8);
        outb(BASE + 0x0a, bytes.len() as u8);
        outb(BASE + 0x0b, (bytes.len() >> 8) as u8);
        outb(COMMAND, 0x0a); // start, remote DMA read
        let mut index = 0;
        while index < bytes.len() {
            let word = inw(DATA).to_le_bytes();
            bytes[index] = word[0];
            if index + 1 < bytes.len() {
                bytes[index + 1] = word[1];
            }
            index += 2;
        }
        wait_remote_dma()
    }
}

fn wait_remote_dma() -> Result<(), Error> {
    let mut remaining = POLL_LIMIT;
    unsafe {
        while remaining != 0 {
            let status = inb(BASE + 7);
            if status & 0x40 != 0 {
                outb(BASE + 7, 0x40);
                return Ok(());
            }
            remaining -= 1;
        }
    }
    Err(Error::Timeout)
}

fn reset_receive_ring() {
    unsafe {
        outb(COMMAND, 0x62);
        let current = inb(BASE + 7);
        outb(COMMAND, 0x22);
        let boundary = if current == RX_START {
            RX_STOP - 1
        } else if current > RX_START && current < RX_STOP {
            current - 1
        } else {
            RX_START
        };
        outb(BASE + 3, boundary);
    }
}
