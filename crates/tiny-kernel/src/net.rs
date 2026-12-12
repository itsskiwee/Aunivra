//! One opt-in local IPv4 endpoint. Build replies directly in the RX buffer.
use crate::{Console, ne2000, write_decimal, write_hex_byte};

const IP: [u8; 4] = [10, 0, 2, 15];

#[derive(Default)]
pub struct Link {
    mac: Option<[u8; 6]>,
    received: u32,
    sent: u32,
}

impl Link {
    pub fn poll(&mut self) -> bool {
        let Some(mac) = self.mac else { return false };
        // Only the foreground loop accesses this buffer. IRQ0 touches only ticks.
        static mut FRAME: [u8; 1518] = [0; 1518];
        let ptr = &raw mut FRAME;
        let buf = unsafe { &mut *ptr };
        match ne2000::receive_frame(buf) {
            Ok(Some(n)) => {
                self.received = self.received.wrapping_add(1);
                if let Some(size) = reply(&mut buf[..n], mac) {
                    if ne2000::send_frame(&buf[..size]).is_err() {
                        self.mac = None;
                        return false;
                    }
                    self.sent = self.sent.wrapping_add(1);
                }
                true
            }
            Err(_) => {
                self.mac = None;
                false
            }
            Ok(None) => false,
        }
    }
}

pub fn start(c: &mut Console) {
    c.network = Link::default();
    let Ok(mac) = ne2000::initialize() else {
        c.write(b"NE2000 unavailable\n");
        return;
    };
    c.network.mac = Some(mac);
    c.write(b"NE2000 ");
    for (i, b) in mac.into_iter().enumerate() {
        if i != 0 {
            c.put(b':');
        }
        write_hex_byte(c, b);
    }
    c.write(b" 10.0.2.15 ICMP and UDP echo port 7\n");
}

pub fn status(c: &mut Console) {
    if c.network.mac.is_none() {
        c.write(b"offline\n");
        return;
    }
    c.write(b"received ");
    write_decimal(c, c.network.received);
    c.write(b" sent ");
    write_decimal(c, c.network.sent);
    c.put(b'\n');
}

fn checksum(bytes: &[u8], mut sum: u32) -> u16 {
    for pair in bytes.chunks(2) {
        sum += u16::from_be_bytes([pair[0], pair.get(1).copied().unwrap_or(0)]) as u32;
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn reply(frame: &mut [u8], mac: [u8; 6]) -> Option<usize> {
    if frame.len() < 42 || frame[6] & 1 != 0 || frame[6..12] == [0; 6] {
        return None;
    }
    let (eth, body) = frame.split_at_mut(14);
    let n = match eth[12..] {
        [8, 6] if eth[..6] == mac || eth[..6] == [255; 6] => {
            if body[..8] != [0, 1, 8, 0, 6, 4, 0, 1]
                || body[24..28] != IP
                || body[8..14] != eth[6..12]
            {
                return None;
            }
            body[7] = 2;
            body.copy_within(8..18, 18);
            body[8..14].copy_from_slice(&mac);
            body[14..18].copy_from_slice(&IP);
            28
        }
        [8, 0] if eth[..6] == mac => {
            let size = u16::from_be_bytes([body[2], body[3]]) as usize;
            let (ip, data) = body.get_mut(..size)?.split_at_mut_checked(20)?;
            if data.len() < 8
                || ip[0] != 0x45
                || ip[8] == 0
                || ip[6] & !0x40 != 0
                || ip[7] != 0
                || ip[16..20] != IP
                || ip[12..15] != IP[..3]
                || matches!(ip[15], 0 | 15 | 255)
                || checksum(ip, 0) != 0
            {
                return None;
            }
            match ip[9] {
                1 if data[..2] == [8, 0] && checksum(data, 0) == 0 => {
                    data[..4].fill(0);
                    let check = checksum(data, 0);
                    data[2..4].copy_from_slice(&check.to_be_bytes());
                }
                17 if data[2..4] == [0, 7]
                    && data[..2] != [0, 0]
                    && data[4..6] == (data.len() as u16).to_be_bytes() =>
                {
                    // Swapping addresses and ports preserves the UDP checksum.
                    let pseudo = !checksum(&ip[12..20], 17 + data.len() as u32);
                    if data[6..8] != [0, 0] && checksum(data, pseudo as u32) != 0 {
                        return None;
                    }
                    data[..4].rotate_left(2);
                }
                _ => return None,
            }
            ip[12..20].rotate_left(4);
            ip[8] = 64;
            ip[10..12].fill(0);
            let check = checksum(ip, 0);
            ip[10..12].copy_from_slice(&check.to_be_bytes());
            size
        }
        _ => return None,
    };
    eth.copy_within(6..12, 0);
    eth[6..12].copy_from_slice(&mac);
    Some(14 + n)
}
