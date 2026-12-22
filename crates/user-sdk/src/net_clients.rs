//! Small IPv4 DHCP and DNS clients for userspace programs.
use crate::{self as sdk, Endpoint};

#[derive(Clone, Copy, Default, Debug)]
pub struct Lease {
    pub address: u32,
    pub mask: u32,
    pub gateway: u32,
    pub dns: u32,
    pub server: u32,
    pub seconds: u32,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn transaction() -> u32 {
    let mut random = [0; 4];
    if sdk::random_bytes(&mut random) {
        u32::from_le_bytes(random)
    } else {
        sdk::process_id() as u32 ^ unsafe { sdk::syscall(25, 0, 0, 0, 0).0 as u32 }.rotate_left(13)
    }
}

fn dhcp_packet(mac: [u8; 6], xid: u32, request: Option<Lease>) -> [u8; 300] {
    let mut p = [0; 300];
    p[0] = 1;
    p[1] = 1;
    p[2] = 6;
    p[4..8].copy_from_slice(&xid.to_be_bytes());
    p[10..12].copy_from_slice(&0x8000u16.to_be_bytes());
    p[28..34].copy_from_slice(&mac);
    p[236..240].copy_from_slice(&[99, 130, 83, 99]);
    let mut at = 240;
    p[at..at + 3].copy_from_slice(&[53, 1, if request.is_some() { 3 } else { 1 }]);
    at += 3;
    p[at..at + 6].copy_from_slice(&[55, 4, 1, 3, 6, 51]);
    at += 6;
    p[at..at + 3].copy_from_slice(&[61, 7, 1]);
    p[at + 3..at + 9].copy_from_slice(&mac);
    at += 9;
    if let Some(lease) = request {
        for (kind, value) in [(50, lease.address), (54, lease.server)] {
            p[at..at + 2].copy_from_slice(&[kind, 4]);
            p[at + 2..at + 6].copy_from_slice(&value.to_be_bytes());
            at += 6;
        }
    }
    p[at] = 255;
    p
}

fn dhcp_reply(bytes: &[u8], mac: [u8; 6], xid: u32) -> Option<(u8, Lease)> {
    if bytes.len() < 240
        || bytes[0..3] != [2, 1, 6]
        || u32_at(bytes, 4)? != xid
        || bytes[28..34] != mac
        || bytes[236..240] != [99, 130, 83, 99]
    {
        return None;
    }
    let mut lease = Lease {
        address: u32_at(bytes, 16)?,
        ..Lease::default()
    };
    let mut kind = 0;
    let mut at = 240;
    while at < bytes.len() {
        let option = bytes[at];
        at += 1;
        if option == 0 {
            continue;
        }
        if option == 255 {
            break;
        }
        let length = usize::from(*bytes.get(at)?);
        at += 1;
        let value = bytes.get(at..at + length)?;
        match (option, length) {
            (53, 1) => kind = value[0],
            (1, 4) => lease.mask = u32_at(value, 0)?,
            (3, n) if n >= 4 && n % 4 == 0 => lease.gateway = u32_at(value, 0)?,
            (6, n) if n >= 4 && n % 4 == 0 => lease.dns = u32_at(value, 0)?,
            (51, 4) => lease.seconds = u32_at(value, 0)?,
            (54, 4) => lease.server = u32_at(value, 0)?,
            _ => {}
        }
        at += length;
    }
    (kind != 0 && lease.address != 0 && lease.server != 0).then_some((kind, lease))
}

fn wait_dhcp(fd: u64, mac: [u8; 6], xid: u32, expected: u8) -> Option<Lease> {
    let mut buffer = [0; 576];
    for _ in 0..200 {
        let mut source = Endpoint::default();
        let length = sdk::receive_from(fd, &mut buffer, &mut source);
        if length != sdk::ERROR && source.port == 67 {
            if let Some((kind, lease)) = dhcp_reply(&buffer[..length as usize], mac, xid) {
                if kind == expected {
                    return Some(lease);
                }
                if kind == 6 {
                    return None;
                }
            }
        }
        sdk::sleep(1);
    }
    None
}

/// Acquire and install an IPv4 lease. Requires the root identity.
pub fn dhcp() -> Option<Lease> {
    let mac = sdk::network_mac()?;
    if !sdk::configure_network(0, 0, 0) {
        return None;
    }
    let fd = sdk::udp_socket();
    if fd == sdk::ERROR {
        return None;
    }
    let result = (|| {
        if !sdk::bind_udp(fd, 0, 68) {
            return None;
        }
        let xid = transaction();
        let destination = Endpoint {
            address: u32::MAX,
            port: 67,
            reserved: 0,
        };
        for _ in 0..3 {
            let discover = dhcp_packet(mac, xid, None);
            if sdk::send_to(fd, &discover, destination) != discover.len() as u64 {
                continue;
            }
            let Some(offer) = wait_dhcp(fd, mac, xid, 2) else {
                continue;
            };
            let request = dhcp_packet(mac, xid, Some(offer));
            if sdk::send_to(fd, &request, destination) != request.len() as u64 {
                continue;
            }
            let Some(mut lease) = wait_dhcp(fd, mac, xid, 5) else {
                continue;
            };
            if lease.address != offer.address || lease.server != offer.server {
                continue;
            }
            if lease.mask == 0 {
                lease.mask = offer.mask;
            }
            if lease.gateway == 0 {
                lease.gateway = offer.gateway;
            }
            if lease.dns == 0 {
                lease.dns = offer.dns;
            }
            if lease.seconds == 0 {
                lease.seconds = offer.seconds;
            }
            if sdk::configure_network(lease.address, lease.mask, lease.gateway) {
                return Some(lease);
            }
        }
        None
    })();
    sdk::close(fd);
    result
}

/// Parse a dotted decimal IPv4 address into the SDK's host-order representation.
pub fn ipv4(text: &str) -> Option<u32> {
    let mut parts = text.split('.');
    let mut result = 0;
    for _ in 0..4 {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut value = 0u16;
        for b in part.bytes() {
            value = value * 10 + u16::from(b - b'0');
        }
        if value > 255 {
            return None;
        }
        result = (result << 8) | u32::from(value);
    }
    parts.next().is_none().then_some(result)
}

fn name_at(bytes: &[u8], start: usize, output: &mut [u8; 256]) -> Option<(usize, usize)> {
    let mut at = start;
    let mut end = None;
    let mut length = 0;
    for _ in 0..128 {
        let size = usize::from(*bytes.get(at)?);
        if size == 0 {
            return Some((end.unwrap_or(at + 1), length));
        }
        if size & 0xc0 == 0xc0 {
            let pointer = usize::from(u16_at(bytes, at)? & 0x3fff);
            if pointer >= bytes.len() {
                return None;
            }
            if end.is_none() {
                end = Some(at + 2);
            }
            at = pointer;
            continue;
        }
        if size > 63 {
            return None;
        }
        at += 1;
        let label = bytes.get(at..at + size)?;
        if length != 0 {
            *output.get_mut(length)? = b'.';
            length += 1;
        }
        if length + size > 253 {
            return None;
        }
        for &byte in label {
            if !byte.is_ascii_alphanumeric() && byte != b'-' {
                return None;
            }
            output[length] = byte.to_ascii_lowercase();
            length += 1;
        }
        at += size;
    }
    None
}

fn dns_answer(bytes: &[u8], id: u16, name: &[u8]) -> Option<u32> {
    if bytes.len() < 12
        || u16_at(bytes, 0)? != id
        || u16_at(bytes, 2)? & 0xfa0f != 0x8000
        || u16_at(bytes, 4)? != 1
    {
        return None;
    }
    let answers = usize::from(u16_at(bytes, 6)?);
    if answers > 64 {
        return None;
    }
    let mut wanted = [0; 256];
    let (mut at, mut wanted_len) = name_at(bytes, 12, &mut wanted)?;
    if !wanted[..wanted_len].eq_ignore_ascii_case(name)
        || u16_at(bytes, at)? != 1
        || u16_at(bytes, at + 2)? != 1
    {
        return None;
    }
    at += 4;
    for _ in 0..answers {
        let mut owner = [0; 256];
        let (next, owner_len) = name_at(bytes, at, &mut owner)?;
        at = next;
        let kind = u16_at(bytes, at)?;
        let class = u16_at(bytes, at + 2)?;
        let length = usize::from(u16_at(bytes, at + 8)?);
        at = at.checked_add(10)?;
        let data = bytes.get(at..at.checked_add(length)?)?;
        if class == 1 && owner[..owner_len] == wanted[..wanted_len] {
            if kind == 1 && length == 4 {
                return u32_at(data, 0);
            }
            if kind == 5 {
                let (end, count) = name_at(bytes, at, &mut wanted)?;
                if end > at + length {
                    return None;
                }
                wanted_len = count;
            }
        }
        at += length;
    }
    None
}

/// Resolve an A record using a specified DNS server and UDP port.
pub fn resolve_at(server: u32, port: u16, name: &str) -> Option<u32> {
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() || name.len() > 253 || port == 0 {
        return None;
    }
    let mut query = [0; 512];
    let id = transaction() as u16;
    query[..2].copy_from_slice(&id.to_be_bytes());
    query[2..4].copy_from_slice(&0x0100u16.to_be_bytes());
    query[4..6].copy_from_slice(&1u16.to_be_bytes());
    let mut at = 12;
    for label in name.split('.') {
        if label.is_empty()
            || label.len() > 63
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
        *query.get_mut(at)? = label.len() as u8;
        at += 1;
        query
            .get_mut(at..at + label.len())?
            .copy_from_slice(label.as_bytes());
        at += label.len();
    }
    query.get_mut(at..at + 5)?.copy_from_slice(&[0, 0, 1, 0, 1]);
    at += 5;
    let fd = sdk::udp_socket();
    if fd == sdk::ERROR {
        return None;
    }
    let destination = Endpoint {
        address: server,
        port,
        reserved: 0,
    };
    let result = (|| {
        for _ in 0..3 {
            if sdk::send_to(fd, &query[..at], destination) != at as u64 {
                continue;
            }
            let mut response = [0; 512];
            for _ in 0..200 {
                let mut source = Endpoint::default();
                let n = sdk::receive_from(fd, &mut response, &mut source);
                if n != sdk::ERROR && source == destination {
                    if let Some(address) = dns_answer(&response[..n as usize], id, name.as_bytes())
                    {
                        return Some(address);
                    }
                }
                sdk::sleep(1);
            }
        }
        None
    })();
    sdk::close(fd);
    result
}

pub fn resolve(server: u32, name: &str) -> Option<u32> {
    resolve_at(server, 53, name)
}
