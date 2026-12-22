//! IPv4 loopback, UDP datagrams and TCP streams. Packets pass through the same
//! IPv4 and transport validation on both send and receive paths.
use alloc::{collections::VecDeque, vec::Vec};

const LOOPBACK: u32 = 0x7f00_0001;
const MTU: usize = 1500;
const WINDOW: usize = 8192;
const MSS: usize = MTU - 40;
const RETRANSMIT_NS: u64 = 500_000_000;
const MAX_RETRIES: u8 = 5;
const MAX_FLIGHTS: usize = 32;
const MAX_SOCKETS: usize = 256;
const MAX_DATAGRAMS: usize = 16;
const MAX_PINGS: usize = 32;
const PING_TIMEOUT_NS: u64 = 3_000_000_000;
const FIN: u8 = 1;
const SYN: u8 = 2;
const ACK: u8 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Address {
    ip: u32,
    port: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Udp,
    Tcp,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    New,
    Listen,
    SynSent,
    SynReceived,
    Established,
    CloseWait,
    FinWait,
    Closed,
}

struct Datagram {
    from: Address,
    data: Vec<u8>,
}

struct Flight {
    start: u32,
    end: u32,
    flags: u8,
    data: Vec<u8>,
    sent_ns: u64,
    retries: u8,
}

struct Ping {
    id: u64,
    owner: u64,
    target: u32,
    started: u64,
    reply_ns: Option<u64>,
}
struct Socket {
    id: u64,
    kind: Kind,
    state: State,
    local: Option<Address>,
    remote: Option<Address>,
    stream: VecDeque<u8>,
    datagrams: VecDeque<Datagram>,
    pending: VecDeque<u64>,
    listener: Option<u64>,
    backlog: usize,
    send_next: u32,
    send_acked: u32,
    receive_next: u32,
    peer_window: usize,
    congestion_window: usize,
    slow_start_threshold: usize,
    flights: VecDeque<Flight>,
}

impl Socket {
    fn new(id: u64, kind: Kind) -> Self {
        Self {
            id,
            kind,
            state: State::New,
            local: None,
            remote: None,
            stream: VecDeque::new(),
            datagrams: VecDeque::new(),
            pending: VecDeque::new(),
            listener: None,
            backlog: 0,
            send_next: 0,
            send_acked: 0,
            receive_next: 0,
            peer_window: WINDOW,
            congestion_window: 2 * MSS,
            slow_start_threshold: WINDOW,
            flights: VecDeque::new(),
        }
    }
}

pub struct Network {
    sockets: Vec<Socket>,
    packets: VecDeque<Vec<u8>>,
    configuration: Option<Configuration>,
    neighbors: [Option<Neighbor>; 8],
    pending: VecDeque<(u32, Vec<u8>)>,
    next_id: u64,
    next_port: u16,
    sequence: u32,
    ping_reply: Option<u16>,
    ping_sequence: u16,
    pings: Vec<Ping>,
    #[cfg(feature = "test-net-loss")]
    dropped_syn: bool,
    #[cfg(feature = "test-net-loss")]
    dropped_data: bool,
}

fn bytes(size: usize) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(size).ok()?;
    data.resize(size, 0);
    Some(data)
}

fn sum(mut value: u32, data: &[u8]) -> u32 {
    let mut chunks = data.chunks_exact(2);
    for word in &mut chunks {
        value += u32::from(u16::from_be_bytes([word[0], word[1]]));
    }
    if let Some(&last) = chunks.remainder().first() {
        value += u32::from(last) << 8;
    }
    value
}
fn finish(mut value: u32) -> u16 {
    while value >> 16 != 0 {
        value = (value & 0xffff) + (value >> 16);
    }
    !(value as u16)
}
fn transport_checksum(src: u32, dst: u32, protocol: u8, data: &[u8]) -> u16 {
    let mut value = sum(0, &src.to_be_bytes());
    value = sum(value, &dst.to_be_bytes());
    finish(sum(value + u32::from(protocol) + data.len() as u32, data))
}
fn word(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}
fn dword(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}
fn endpoint(ip: u64, port: u64) -> Option<Address> {
    if ip > u32::MAX as u64 || port > u16::MAX as u64 {
        return None;
    }
    Some(Address {
        ip: ip as u32,
        port: port as u16,
    })
}
fn local_ip(ip: u32) -> bool {
    ip >> 24 == 127
}
fn packed(e: Address) -> u64 {
    u64::from(e.ip) << 16 | u64::from(e.port)
}

#[derive(Clone, Copy)]
struct Configuration {
    address: u32,
    mask: u32,
    gateway: u32,
}

#[derive(Clone, Copy)]
struct Neighbor {
    address: u32,
    mac: [u8; 6],
}

impl Network {
    pub const fn new() -> Self {
        Self {
            sockets: Vec::new(),
            packets: VecDeque::new(),
            configuration: None,
            neighbors: [None; 8],
            pending: VecDeque::new(),
            next_id: 1,
            next_port: 49152,
            sequence: 0x1020_3040,
            ping_reply: None,
            ping_sequence: 0,
            pings: Vec::new(),
            #[cfg(feature = "test-net-loss")]
            dropped_syn: false,
            #[cfg(feature = "test-net-loss")]
            dropped_data: false,
        }
    }

    fn configure(&mut self, config: Configuration) -> Option<()> {
        let inverted = !config.mask;
        let acquiring = config.address == 0 && config.mask == 0 && config.gateway == 0;
        if crate::virtio_net::mac().is_none()
            || !acquiring
                && (config.address == 0
                    || config.address >> 24 == 127
                    || config.address >> 28 >= 14
                    || config.mask == 0
                    || inverted & inverted.wrapping_add(1) != 0
                    || config.gateway != 0
                        && (config.gateway & config.mask) != (config.address & config.mask))
        {
            return None;
        }
        self.configuration = Some(config);
        self.neighbors = [None; 8];
        self.pending.clear();
        Some(())
    }

    fn ethernet(&self, destination: [u8; 6], kind: u16, payload: &[u8]) -> Option<()> {
        let source = crate::virtio_net::mac()?;
        if payload.len() > MTU {
            return None;
        }
        let mut frame = [0u8; crate::virtio_net::MAX_FRAME];
        frame[..6].copy_from_slice(&destination);
        frame[6..12].copy_from_slice(&source);
        frame[12..14].copy_from_slice(&kind.to_be_bytes());
        frame[14..14 + payload.len()].copy_from_slice(payload);
        let length = (14 + payload.len()).max(60);
        let result = crate::virtio_net::transmit(&frame[..length]);
        if result.is_some() {
            TX_PACKETS.fetch_add(1, Ordering::Relaxed);
            TX_BYTES.fetch_add(length as u64, Ordering::Relaxed);
        } else {
            TX_DROPPED.fetch_add(1, Ordering::Relaxed);
        }
        result
    }

    fn arp(&self, operation: u16, target: u32, target_mac: [u8; 6]) -> Option<()> {
        let config = self.configuration?;
        let mac = crate::virtio_net::mac()?;
        let mut packet = [0u8; 28];
        packet[..2].copy_from_slice(&1u16.to_be_bytes());
        packet[2..4].copy_from_slice(&0x0800u16.to_be_bytes());
        packet[4] = 6;
        packet[5] = 4;
        packet[6..8].copy_from_slice(&operation.to_be_bytes());
        packet[8..14].copy_from_slice(&mac);
        packet[14..18].copy_from_slice(&config.address.to_be_bytes());
        packet[18..24].copy_from_slice(&target_mac);
        packet[24..28].copy_from_slice(&target.to_be_bytes());
        self.ethernet(
            if operation == 1 {
                [0xff; 6]
            } else {
                target_mac
            },
            0x0806,
            &packet,
        )
    }

    fn send_external(&mut self, destination: u32, packet: Vec<u8>) -> Option<()> {
        let config = self.configuration?;
        if destination == u32::MAX || destination == (config.address | !config.mask) {
            return self.ethernet([0xff; 6], 0x0800, &packet);
        }
        let next = if destination & config.mask == config.address & config.mask {
            destination
        } else {
            config.gateway
        };
        if next == 0 {
            return None;
        }
        if let Some(neighbor) = self.neighbors.iter().flatten().find(|n| n.address == next) {
            return self.ethernet(neighbor.mac, 0x0800, &packet);
        }
        if self.pending.len() >= 16 {
            return None;
        }
        self.pending.try_reserve(1).ok()?;
        self.arp(1, next, [0; 6])?;
        self.pending.push_back((next, packet));
        Some(())
    }

    fn receive_ethernet(&mut self, frame: &[u8]) -> Option<()> {
        let config = self.configuration?;
        let mac = crate::virtio_net::mac()?;
        if frame.len() < 14 || frame[..6] != mac && frame[..6] != [0xff; 6] {
            return None;
        }
        match word(frame, 12) {
            0x0800 => self.receive_packet(&frame[14..]),
            0x0806 => {
                let p = &frame[14..];
                if p.len() < 28
                    || word(p, 0) != 1
                    || word(p, 2) != 0x0800
                    || p[4] != 6
                    || p[5] != 4
                    || !matches!(word(p, 6), 1 | 2)
                    || p[8..14] != frame[6..12]
                    || p[8] & 1 != 0
                    || dword(p, 24) != config.address
                {
                    return None;
                }
                let address = dword(p, 14);
                if address == 0 || address & config.mask != config.address & config.mask {
                    return None;
                }
                let sender: [u8; 6] = p[8..14].try_into().ok()?;
                let slot = self
                    .neighbors
                    .iter()
                    .position(|n| n.is_some_and(|n| n.address == address))
                    .or_else(|| self.neighbors.iter().position(Option::is_none))
                    .unwrap_or(0);
                self.neighbors[slot] = Some(Neighbor {
                    address,
                    mac: sender,
                });
                if word(p, 6) == 1 {
                    let _ = self.arp(2, address, sender);
                }
                for _ in 0..self.pending.len() {
                    let (next, packet) = self.pending.pop_front()?;
                    if next == address {
                        let _ = self.ethernet(sender, 0x0800, &packet);
                    } else {
                        self.pending.push_back((next, packet));
                    }
                }
                Some(())
            }
            _ => None,
        }
    }

    fn poll_interface(&mut self) {
        if self.configuration.is_none() {
            return;
        }
        let mut frame = [0u8; crate::virtio_net::MAX_FRAME];
        for _ in 0..16 {
            let Some(length) = crate::virtio_net::receive(&mut frame) else {
                break;
            };
            RX_PACKETS.fetch_add(1, Ordering::Relaxed);
            RX_BYTES.fetch_add(length as u64, Ordering::Relaxed);
            if self.receive_ethernet(&frame[..length]).is_none() {
                RX_DROPPED.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    fn index(&self, id: u64) -> Option<usize> {
        self.sockets.iter().position(|s| s.id == id)
    }
    fn add(&mut self, kind: Kind) -> Option<u64> {
        if self.sockets.len() == MAX_SOCKETS {
            return None;
        }
        self.sockets.try_reserve(1).ok()?;
        let id = self.next_id;
        self.next_id = id.checked_add(1)?;
        self.sockets.push(Socket::new(id, kind));
        Some(id)
    }
    pub fn socket(&mut self, kind: u64) -> Option<u64> {
        self.add(match kind {
            1 => Kind::Udp,
            2 => Kind::Tcp,
            _ => return None,
        })
    }
    fn port_used(&self, kind: Kind, local: Address) -> bool {
        self.sockets.iter().any(|s| {
            s.kind == kind
                && s.local.is_some_and(|e| {
                    e.port == local.port && (e.ip == 0 || local.ip == 0 || e.ip == local.ip)
                })
        })
    }
    pub fn bind(&mut self, id: u64, ip: u64, port: u64) -> Option<()> {
        let i = self.index(id)?;
        if self.sockets[i].local.is_some() || self.sockets[i].state != State::New {
            return None;
        }
        let mut e = endpoint(ip, port)?;
        if e.ip != 0 && !local_ip(e.ip) && self.configuration.is_none_or(|c| c.address != e.ip) {
            return None;
        }
        let kind = self.sockets[i].kind;
        if e.port == 0 {
            let mut found = false;
            for _ in 0..16384 {
                e.port = self.next_port;
                self.next_port = if self.next_port == u16::MAX {
                    49152
                } else {
                    self.next_port + 1
                };
                if !self.port_used(kind, e) {
                    found = true;
                    break;
                }
            }
            if !found {
                return None;
            }
        } else if self.port_used(kind, e) {
            return None;
        }
        self.sockets[i].local = Some(e);
        Some(())
    }
    fn ensure_local(&mut self, id: u64, destination: u32) -> Option<Address> {
        let source = if local_ip(destination) {
            LOOPBACK
        } else {
            self.configuration?.address
        };
        let i = self.index(id)?;
        if self.sockets[i].local.is_none() {
            self.bind(id, u64::from(source), 0)?;
        }
        let mut local = self.sockets[self.index(id)?].local?;
        if local.ip == 0 {
            local.ip = source;
            let index = self.index(id)?;
            self.sockets[index].local = Some(local);
        }
        Some(local)
    }
    pub fn listen(&mut self, id: u64, backlog: u64) -> Option<()> {
        let i = self.index(id)?;
        let s = &mut self.sockets[i];
        if s.kind != Kind::Tcp || s.local.is_none() || s.state != State::New || backlog == 0 {
            return None;
        }
        s.pending.try_reserve((backlog as usize).min(32)).ok()?;
        s.backlog = (backlog as usize).min(32);
        s.state = State::Listen;
        Some(())
    }
    fn initial_sequence(&mut self) -> u32 {
        self.sequence = self.sequence.wrapping_add(0x9e37_79b9);
        self.sequence
    }
    pub fn connect(&mut self, id: u64, ip: u64, port: u64) -> Option<()> {
        let remote = endpoint(ip, port)?;
        if !local_ip(remote.ip) && self.configuration.is_none() || remote.port == 0 {
            return None;
        }
        let i = self.index(id)?;
        if self.sockets[i].state != State::New {
            return None;
        }
        self.ensure_local(id, remote.ip)?;
        let seq = self.initial_sequence();
        let s = &mut self.sockets[i];
        s.remote = Some(remote);
        if s.kind == Kind::Udp {
            return Some(());
        }
        s.state = State::SynSent;
        s.send_next = seq;
        s.send_acked = seq;
        self.tcp_send(id, SYN, &[])?;
        self.pump();
        let i = self.index(id)?;
        if self.sockets[i].state == State::Established
            || !local_ip(remote.ip) && self.sockets[i].state == State::SynSent
        {
            Some(())
        } else {
            self.sockets[i].state = State::New;
            self.sockets[i].remote = None;
            None
        }
    }
    pub fn accept(&mut self, id: u64) -> Option<u64> {
        self.pump();
        let i = self.index(id)?;
        if self.sockets[i].state != State::Listen {
            return None;
        }
        let child = self.sockets[i].pending.pop_front()?;
        let c = self.index(child)?;
        self.sockets[c].listener = None;
        Some(child)
    }

    fn ip_send(&mut self, src: u32, dst: u32, protocol: u8, payload: &[u8]) -> Option<()> {
        let loopback = local_ip(src) && local_ip(dst);
        if !loopback && self.configuration.is_none_or(|c| c.address != src)
            || payload.len() + 20 > MTU
            || self.packets.len() >= 128
        {
            return None;
        }
        let mut packet = bytes(20 + payload.len())?;
        packet[0] = 0x45;
        let length = packet.len() as u16;
        packet[2..4].copy_from_slice(&length.to_be_bytes());
        packet[6] = 0x40;
        packet[8] = 64;
        packet[9] = protocol;
        packet[12..16].copy_from_slice(&src.to_be_bytes());
        packet[16..20].copy_from_slice(&dst.to_be_bytes());
        let checksum = finish(sum(0, &packet[..20]));
        packet[10..12].copy_from_slice(&checksum.to_be_bytes());
        packet[20..].copy_from_slice(payload);
        if !loopback {
            return self.send_external(dst, packet);
        }
        self.packets.try_reserve(1).ok()?;
        self.packets.push_back(packet);
        Some(())
    }
    fn tcp_send_at(&mut self, id: u64, sequence: u32, flags: u8, data: &[u8]) -> Option<()> {
        let i = self.index(id)?;
        let s = &self.sockets[i];
        let src = s.local?;
        let dst = s.remote?;
        let mut segment = bytes(20 + data.len())?;
        segment[..2].copy_from_slice(&src.port.to_be_bytes());
        segment[2..4].copy_from_slice(&dst.port.to_be_bytes());
        segment[4..8].copy_from_slice(&sequence.to_be_bytes());
        segment[8..12].copy_from_slice(&s.receive_next.to_be_bytes());
        segment[12] = 5 << 4;
        segment[13] = flags;
        segment[14..16].copy_from_slice(&((WINDOW - s.stream.len()) as u16).to_be_bytes());
        segment[20..].copy_from_slice(data);
        let checksum = transport_checksum(src.ip, dst.ip, 6, &segment);
        segment[16..18].copy_from_slice(&checksum.to_be_bytes());
        #[cfg(feature = "test-net-loss")]
        if !local_ip(dst.ip) {
            if flags & (SYN | ACK) == SYN && !self.dropped_syn {
                self.dropped_syn = true;
                crate::serial_line("AUNIVRA: TEST_NET_DROP_SYN");
                return Some(());
            }
            if !data.is_empty() && !self.dropped_data {
                self.dropped_data = true;
                crate::serial_line("AUNIVRA: TEST_NET_DROP_DATA");
                return Some(());
            }
        }
        self.ip_send(src.ip, dst.ip, 6, &segment)
    }

    fn tcp_send(&mut self, id: u64, flags: u8, data: &[u8]) -> Option<()> {
        let i = self.index(id)?;
        let sequence = self.sockets[i].send_next;
        let advance = data.len() as u32 + u32::from(flags & SYN != 0) + u32::from(flags & FIN != 0);
        let end = sequence.wrapping_add(advance);
        let flight = if advance != 0 {
            if self.sockets[i].flights.len() >= MAX_FLIGHTS {
                return None;
            }
            self.sockets[i].flights.try_reserve(1).ok()?;
            let mut payload = bytes(data.len())?;
            payload.copy_from_slice(data);
            Some(Flight {
                start: sequence,
                end,
                flags,
                data: payload,
                sent_ns: crate::timer::monotonic_ns(),
                retries: 0,
            })
        } else {
            None
        };
        self.tcp_send_at(id, sequence, flags, data)?;
        if let Some(flight) = flight {
            self.sockets[i].flights.push_back(flight);
            self.sockets[i].send_next = end;
        }
        Some(())
    }

    fn acknowledge(socket: &mut Socket, ack: u32, window: usize) -> Option<()> {
        let amount = ack.wrapping_sub(socket.send_acked);
        if amount > socket.send_next.wrapping_sub(socket.send_acked) {
            return None;
        }
        let previous = socket.send_acked;
        while let Some(front) = socket.flights.front_mut() {
            if front.end.wrapping_sub(previous) <= amount {
                socket.flights.pop_front();
            } else {
                let mut consumed = ack.wrapping_sub(front.start) as usize;
                if consumed == 0 || consumed > front.end.wrapping_sub(front.start) as usize {
                    break;
                }
                if front.flags & SYN != 0 && consumed != 0 {
                    front.flags &= !SYN;
                    consumed -= 1;
                }
                let bytes = consumed.min(front.data.len());
                front.data.drain(..bytes);
                consumed -= bytes;
                if consumed != 0 {
                    front.flags &= !FIN;
                }
                front.start = ack;
                break;
            }
        }
        socket.send_acked = ack;
        socket.peer_window = window;
        if amount != 0 {
            let increment = if socket.congestion_window < socket.slow_start_threshold {
                amount as usize
            } else {
                (MSS * amount as usize / socket.congestion_window.max(1)).max(1)
            };
            socket.congestion_window = (socket.congestion_window + increment).min(WINDOW);
        }
        Some(())
    }

    fn retransmit(&mut self) {
        let now = crate::timer::monotonic_ns();
        for i in 0..self.sockets.len() {
            let Some(front) = self.sockets[i].flights.front() else {
                continue;
            };
            let timeout = RETRANSMIT_NS.saturating_mul(1u64 << front.retries.min(4));
            if now.saturating_sub(front.sent_ns) < timeout {
                continue;
            }
            if front.retries >= MAX_RETRIES {
                self.sockets[i].flights.clear();
                self.sockets[i].state = State::Closed;
                continue;
            }
            let mut flight = self.sockets[i].flights.pop_front().unwrap();
            let id = self.sockets[i].id;
            let _ = self.tcp_send_at(id, flight.start, flight.flags, &flight.data);
            flight.retries += 1;
            flight.sent_ns = now;
            let socket = &mut self.sockets[i];
            socket.slow_start_threshold = (socket.congestion_window / 2).max(2 * MSS);
            socket.congestion_window = MSS;
            socket.flights.push_front(flight);
        }
    }

    fn udp_receive(&mut self, src: u32, dst: u32, data: &[u8]) -> Option<()> {
        if data.len() < 8 {
            return None;
        }
        let length = word(data, 4) as usize;
        if length < 8 || length > data.len() {
            return None;
        }
        let data = &data[..length];
        if word(data, 6) != 0 && transport_checksum(src, dst, 17, data) != 0 {
            return None;
        }
        let from = Address {
            ip: src,
            port: word(data, 0),
        };
        let port = word(data, 2);
        let i = self.sockets.iter().position(|s| {
            s.kind == Kind::Udp
                && s.local
                    .is_some_and(|e| e.port == port && (e.ip == 0 || e.ip == dst))
                && s.remote.is_none_or(|e| e == from)
        })?;
        let s = &mut self.sockets[i];
        if s.datagrams.len() == MAX_DATAGRAMS {
            return None;
        }
        let mut payload = bytes(length - 8)?;
        payload.copy_from_slice(&data[8..]);
        s.datagrams.try_reserve(1).ok()?;
        s.datagrams.push_back(Datagram {
            from,
            data: payload,
        });
        Some(())
    }

    fn tcp_receive(&mut self, src: u32, dst: u32, data: &[u8]) -> Option<()> {
        if data.len() < 20 || transport_checksum(src, dst, 6, data) != 0 {
            return None;
        }
        let header = usize::from(data[12] >> 4) * 4;
        if header < 20 || header > data.len() {
            return None;
        }
        let from = Address {
            ip: src,
            port: word(data, 0),
        };
        let to = Address {
            ip: dst,
            port: word(data, 2),
        };
        let sequence = dword(data, 4);
        let ack = dword(data, 8);
        let flags = data[13];
        let window = word(data, 14) as usize;
        let body = &data[header..];
        let found = self.sockets.iter().position(|s| {
            s.kind == Kind::Tcp
                && s.remote == Some(from)
                && s.local == Some(to)
                && !matches!(s.state, State::New | State::Listen | State::Closed)
        });
        let Some(i) = found else {
            if flags & (SYN | ACK) != SYN || !body.is_empty() {
                return None;
            }
            let l = self.sockets.iter().position(|s| {
                s.state == State::Listen
                    && s.local
                        .is_some_and(|e| e.port == to.port && (e.ip == 0 || e.ip == to.ip))
            })?;
            let listener = self.sockets[l].id;
            let count = self
                .sockets
                .iter()
                .filter(|s| s.listener == Some(listener))
                .count();
            if count >= self.sockets[l].backlog {
                return None;
            }
            let child = self.add(Kind::Tcp)?;
            let c = self.index(child)?;
            let seq = self.initial_sequence();
            let s = &mut self.sockets[c];
            s.local = Some(to);
            s.remote = Some(from);
            s.listener = Some(listener);
            s.state = State::SynReceived;
            s.send_next = seq;
            s.send_acked = seq;
            s.receive_next = sequence.wrapping_add(1);
            s.peer_window = window;
            self.tcp_send(child, SYN | ACK, &[])?;
            return Some(());
        };
        let id = self.sockets[i].id;
        let state = self.sockets[i].state;
        if state == State::SynSent {
            if flags & (SYN | ACK) != SYN | ACK || ack != self.sockets[i].send_next {
                return None;
            }
            Self::acknowledge(&mut self.sockets[i], ack, window)?;
            let s = &mut self.sockets[i];
            s.receive_next = sequence.wrapping_add(1);
            s.state = State::Established;
            self.tcp_send(id, ACK, &[])?;
            return Some(());
        }
        if state == State::SynReceived {
            if flags & ACK == 0
                || ack != self.sockets[i].send_next
                || sequence != self.sockets[i].receive_next
            {
                return None;
            }
            let listener = self.sockets[i].listener?;
            let l = self.index(listener)?;
            self.sockets[l].pending.try_reserve(1).ok()?;
            Self::acknowledge(&mut self.sockets[i], ack, window)?;
            self.sockets[l].pending.push_back(id);
            self.sockets[i].state = State::Established;
            return Some(());
        }
        if flags & SYN != 0 {
            if flags & ACK != 0 && sequence.wrapping_add(1) == self.sockets[i].receive_next {
                self.tcp_send(id, ACK, &[])?;
                return Some(());
            }
            return None;
        }
        let s = &mut self.sockets[i];
        if flags & ACK != 0 {
            Self::acknowledge(s, ack, window)?;
        }
        if !body.is_empty() || flags & FIN != 0 {
            if sequence != s.receive_next || body.len() > WINDOW - s.stream.len() {
                self.tcp_send(id, ACK, &[])?;
                return Some(());
            }
            s.stream.try_reserve(body.len()).ok()?;
            s.stream.extend(body.iter().copied());
            s.receive_next = s.receive_next.wrapping_add(body.len() as u32);
            if flags & FIN != 0 {
                s.receive_next = s.receive_next.wrapping_add(1);
                s.state = if s.state == State::FinWait {
                    State::Closed
                } else {
                    State::CloseWait
                };
            }
            self.tcp_send(id, ACK, &[])?;
        }
        Some(())
    }

    fn icmp_receive(&mut self, src: u32, dst: u32, data: &[u8]) -> Option<()> {
        if data.len() < 8 || finish(sum(0, data)) != 0 {
            return None;
        }
        match (data[0], data[1]) {
            (8, 0) => {
                let mut reply = bytes(data.len())?;
                reply.copy_from_slice(data);
                reply[0] = 0;
                reply[2] = 0;
                reply[3] = 0;
                let checksum = finish(sum(0, &reply));
                reply[2..4].copy_from_slice(&checksum.to_be_bytes());
                self.ip_send(dst, src, 1, &reply)?;
            }
            (0, 0) if word(data, 4) == 0xa117 => {
                self.ping_reply = Some(word(data, 6));
            }
            (0, 0) if word(data, 4) == 0xa118 && data.len() == 16 => {
                let id = u64::from_be_bytes(data[8..16].try_into().ok()?);
                if word(data, 6) != id as u16 { return None; }
                if let Some(ping) = self.pings.iter_mut().find(|p| p.id == id && p.target == src) {
                    let elapsed = crate::timer::monotonic_ns().saturating_sub(ping.started);
                    if elapsed < PING_TIMEOUT_NS { ping.reply_ns = Some(elapsed); }
                }
            }
            _ => {}
        }
        Some(())
    }

    fn receive_packet(&mut self, packet: &[u8]) -> Option<()> {
        if packet.len() < 20 || packet[0] >> 4 != 4 {
            return None;
        }
        let header = usize::from(packet[0] & 15) * 4;
        let total = word(packet, 2) as usize;
        if header < 20
            || header > total
            || total > packet.len()
            || packet[8] == 0
            || word(packet, 6) & 0x3fff != 0
            || finish(sum(0, &packet[..header])) != 0
        {
            return None;
        }
        let src = dword(packet, 12);
        let dst = dword(packet, 16);
        let dhcp = self.configuration.is_some_and(|c| c.address == 0)
            && packet[9] == 17
            && total >= header + 8
            && word(packet, header) == 67
            && word(packet, header + 2) == 68;
        if !(local_ip(src) && local_ip(dst))
            && !dhcp
            && self
                .configuration
                .is_none_or(|c| dst != c.address && dst != u32::MAX && dst != (c.address | !c.mask))
        {
            return None;
        }
        let data = &packet[header..total];
        match packet[9] {
            1 => self.icmp_receive(src, dst, data),
            6 => self.tcp_receive(src, dst, data),
            17 => self.udp_receive(src, dst, data),
            _ => None,
        }
    }
    fn pump(&mut self) {
        self.poll_interface();
        for _ in 0..256 {
            let Some(packet) = self.packets.pop_front() else {
                break;
            };
            let _ = self.receive_packet(&packet);
        }
        self.retransmit();
    }

    pub fn send(&mut self, id: u64, data: &[u8], destination: u64) -> Option<usize> {
        self.pump();
        let i = self.index(id)?;
        let kind = self.sockets[i].kind;
        if kind == Kind::Udp {
            let dst = if destination == 0 {
                self.sockets[i].remote?
            } else {
                endpoint(destination >> 16, destination & 0xffff)?
            };
            if !local_ip(dst.ip) && self.configuration.is_none()
                || dst.port == 0
                || data.len() > MTU - 28
            {
                return None;
            }
            let src = self.ensure_local(id, dst.ip)?;
            let mut segment = bytes(8 + data.len())?;
            segment[..2].copy_from_slice(&src.port.to_be_bytes());
            segment[2..4].copy_from_slice(&dst.port.to_be_bytes());
            let len = segment.len() as u16;
            segment[4..6].copy_from_slice(&len.to_be_bytes());
            segment[8..].copy_from_slice(data);
            let sum = transport_checksum(src.ip, dst.ip, 17, &segment);
            segment[6..8].copy_from_slice(&if sum == 0 { u16::MAX } else { sum }.to_be_bytes());
            self.ip_send(src.ip, dst.ip, 17, &segment)?;
            self.pump();
            return Some(data.len());
        }
        let s = &self.sockets[i];
        if destination != 0 || !matches!(s.state, State::Established | State::CloseWait) {
            return None;
        }
        let outstanding = s.send_next.wrapping_sub(s.send_acked) as usize;
        let n = data.len().min(MSS).min(
            s.peer_window
                .min(s.congestion_window)
                .saturating_sub(outstanding),
        );
        if n == 0 {
            return if data.is_empty() { Some(0) } else { None };
        }
        self.tcp_send(id, ACK, &data[..n])?;
        self.pump();
        Some(n)
    }

    pub fn peek(&self, id: u64, output: &mut [u8]) -> Option<(usize, u64)> {
        let s = &self.sockets[self.index(id)?];
        if output.is_empty() {
            return Some((0, 0));
        }
        if s.kind == Kind::Udp {
            let d = s.datagrams.front()?;
            let n = output.len().min(d.data.len());
            output[..n].copy_from_slice(&d.data[..n]);
            return Some((n, packed(d.from)));
        }
        let peer = s.remote?;
        if s.stream.is_empty() && !matches!(s.state, State::CloseWait | State::Closed) {
            return None;
        }
        let n = output.len().min(s.stream.len());
        for (out, &byte) in output[..n].iter_mut().zip(s.stream.iter()) {
            *out = byte;
        }
        Some((n, packed(peer)))
    }

    pub fn consume(&mut self, id: u64, count: usize) {
        let Some(i) = self.index(id) else {
            return;
        };
        if self.sockets[i].kind == Kind::Udp {
            self.sockets[i].datagrams.pop_front();
        } else if count != 0 {
            self.sockets[i].stream.drain(..count);
            let _ = self.tcp_send(id, ACK, &[]);
            self.pump();
        }
    }

    pub fn shutdown(&mut self, id: u64) -> Option<()> {
        let i = self.index(id)?;
        let state = self.sockets[i].state;
        if !matches!(state, State::Established | State::CloseWait) {
            return None;
        }
        self.tcp_send(id, FIN | ACK, &[])?;
        self.sockets[i].state = if state == State::CloseWait {
            State::Closed
        } else {
            State::FinWait
        };
        self.pump();
        Some(())
    }

    pub fn prune(&mut self, mut live: impl FnMut(u64) -> bool) {
        loop {
            let victim = self
                .sockets
                .iter()
                .find(|s| !live(s.id) && s.listener.is_none_or(|id| self.index(id).is_none()))
                .map(|s| s.id);
            let Some(id) = victim else {
                break;
            };
            let _ = self.shutdown(id);
            if let Some(i) = self.index(id) {
                self.sockets.swap_remove(i);
            }
        }
    }

    pub fn ping(&mut self, ip: u64) -> bool {
        if ip > u32::MAX as u64 || !local_ip(ip as u32) {
            return false;
        }
        self.ping_sequence = self.ping_sequence.wrapping_add(1);
        let seq = self.ping_sequence;
        self.ping_reply = None;
        let mut request = [0u8; 12];
        request[0] = 8;
        request[4..6].copy_from_slice(&0xa117u16.to_be_bytes());
        request[6..8].copy_from_slice(&seq.to_be_bytes());
        request[8..].copy_from_slice(b"ping");
        let checksum = finish(sum(0, &request));
        request[2..4].copy_from_slice(&checksum.to_be_bytes());
        if self.ip_send(LOOPBACK, ip as u32, 1, &request).is_none() {
            return false;
        }
        self.pump();
        self.ping_reply == Some(seq)
    }

    fn begin_ping(&mut self, owner: u64, target: u32) -> Option<u64> {
        if target == 0 || target >> 28 >= 14 { return None; }
        let source = if local_ip(target) { LOOPBACK } else {
            let config = self.configuration?;
            if config.address == 0 || target == (config.address | !config.mask) { return None; }
            config.address
        };
        let now = crate::timer::monotonic_ns();
        self.pings.retain(|p| now.saturating_sub(p.started) < PING_TIMEOUT_NS);
        if self.pings.len() >= MAX_PINGS || self.pings.iter().filter(|p| p.owner == owner).count() >= 4 {
            return None;
        }
        self.pings.try_reserve(1).ok()?;
        let id = self.next_id;
        self.next_id = id.checked_add(1)?;
        let mut request = [0u8; 16];
        request[0] = 8;
        request[4..6].copy_from_slice(&0xa118u16.to_be_bytes());
        request[6..8].copy_from_slice(&(id as u16).to_be_bytes());
        request[8..].copy_from_slice(&id.to_be_bytes());
        let checksum = finish(sum(0, &request));
        request[2..4].copy_from_slice(&checksum.to_be_bytes());
        self.ip_send(source, target, 1, &request)?;
        self.pings.push(Ping { id, owner, target, started: now, reply_ns: None });
        Some(id)
    }

    fn poll_ping(&mut self, owner: u64, id: u64) -> Option<u64> {
        self.pump();
        let index = self.pings.iter().position(|p| p.id == id && p.owner == owner)?;
        if let Some(elapsed) = self.pings[index].reply_ns {
            self.pings.swap_remove(index);
            if self.pings.is_empty() { self.pings = Vec::new(); }
            return Some(elapsed.saturating_add(1));
        }
        if crate::timer::monotonic_ns().saturating_sub(self.pings[index].started) >= PING_TIMEOUT_NS {
            self.pings.swap_remove(index);
            if self.pings.is_empty() { self.pings = Vec::new(); }
            return None;
        }
        Some(0)
    }
}

// The scheduler owns descriptor references. Network state is serialized here.
use crate::sync::SpinLock;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
static NETWORK: SpinLock<Network> = SpinLock::new(Network::new());
static ACTIVE: AtomicBool = AtomicBool::new(false);
static RX_PACKETS: AtomicU64 = AtomicU64::new(0);
static RX_BYTES: AtomicU64 = AtomicU64::new(0);
static RX_DROPPED: AtomicU64 = AtomicU64::new(0);
static TX_PACKETS: AtomicU64 = AtomicU64::new(0);
static TX_BYTES: AtomicU64 = AtomicU64::new(0);
static TX_DROPPED: AtomicU64 = AtomicU64::new(0);

/// Cumulative Ethernet interface counters since boot, or None without a device.
pub fn statistics() -> Option<[u64; 6]> {
    crate::virtio_net::mac()?;
    Some([RX_PACKETS.load(Ordering::Relaxed), RX_BYTES.load(Ordering::Relaxed),
          RX_DROPPED.load(Ordering::Relaxed), TX_PACKETS.load(Ordering::Relaxed),
          TX_BYTES.load(Ordering::Relaxed), TX_DROPPED.load(Ordering::Relaxed)])
}

/// Interface configuration and bounded network resource usage.
pub fn diagnostics() -> [u64; 8] {
    let network = NETWORK.lock();
    let config = network.configuration;
    [
        u64::from(config.is_some_and(|c| c.address != 0)),
        u64::from(config.map_or(0, |c| c.address)),
        u64::from(config.map_or(0, |c| c.mask)),
        u64::from(config.map_or(0, |c| c.gateway)),
        network.sockets.len() as u64,
        network.neighbors.iter().filter(|n| n.is_some()).count() as u64,
        network.pending.len() as u64,
        network.pings.len() as u64,
    ]
}

/// Poll the interface and retransmission timers while the scheduler owns the CPU.
pub fn tick() {
    if ACTIVE.load(Ordering::Acquire) {
        NETWORK.lock().pump();
    }
}

pub fn needs_poll() -> bool {
    if !ACTIVE.load(Ordering::Acquire) { return false; }
    let network = NETWORK.lock();
    !network.sockets.is_empty() || !network.pings.is_empty()
}

pub fn begin_ping(owner: u64, target: u32) -> Option<u64> {
    NETWORK.lock().begin_ping(owner, target)
}

pub fn poll_ping(owner: u64, id: u64) -> Option<u64> {
    NETWORK.lock().poll_ping(owner, id)
}

pub fn cancel_pings(owner: u64) {
    let mut network = NETWORK.lock();
    network.pings.retain(|p| p.owner != owner);
    if network.pings.is_empty() { network.pings = Vec::new(); }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Endpoint {
    pub address: u32,
    pub port: u16,
    pub reserved: u16,
}

pub const MAX_PAYLOAD: usize = MTU - 28;

pub fn socket(kind: u64) -> Option<u64> {
    NETWORK.lock().socket(match kind {
        1 => 2,
        2 => 1,
        _ => return None,
    })
}
pub fn bind(id: u64, address: u32, port: u16, uid: u64) -> Option<()> {
    if port != 0 && port < 1024 && uid != 0 {
        return None;
    }
    NETWORK.lock().bind(id, u64::from(address), u64::from(port))
}
pub fn send(id: u64, destination: Endpoint, bytes: &[u8], _uid: u64) -> Option<usize> {
    let packed = (u64::from(destination.address) << 16) | u64::from(destination.port);
    NETWORK.lock().send(id, bytes, packed)
}
pub fn peek(id: u64, output: &mut [u8]) -> Option<(usize, Endpoint)> {
    let mut network = NETWORK.lock();
    network.pump();
    let (n, source) = network.peek(id, output)?;
    Some((
        n,
        Endpoint {
            address: (source >> 16) as u32,
            port: source as u16,
            reserved: 0,
        },
    ))
}
pub fn consume(id: u64, count: usize) {
    NETWORK.lock().consume(id, count);
}
pub fn retain(live: impl FnMut(u64) -> bool) {
    NETWORK.lock().prune(live);
}
pub fn echo(address: u32) -> Option<()> {
    NETWORK.lock().ping(u64::from(address)).then_some(())
}
pub fn listen(id: u64, backlog: u64) -> Option<()> {
    NETWORK.lock().listen(id, backlog)
}
pub fn connect(id: u64, address: u64, port: u64) -> Option<()> {
    NETWORK.lock().connect(id, address, port)
}
pub fn accept(id: u64) -> Option<u64> {
    NETWORK.lock().accept(id)
}
pub fn shutdown(id: u64) -> Option<()> {
    NETWORK.lock().shutdown(id)
}

pub fn configure(address: u32, mask: u32, gateway: u32) -> Option<()> {
    NETWORK.lock().configure(Configuration {
        address,
        mask,
        gateway,
    })?;
    ACTIVE.store(true, Ordering::Release);
    Some(())
}

pub fn state(id: u64) -> Option<u64> {
    let mut network = NETWORK.lock();
    network.pump();
    let index = network.index(id)?;
    Some(match network.sockets[index].state {
        State::New => 0,
        State::Listen => 1,
        State::SynSent => 2,
        State::SynReceived => 3,
        State::Established => 4,
        State::CloseWait => 5,
        State::FinWait => 6,
        State::Closed => 7,
    })
}

/// Non-consuming socket readiness for descriptor polling.
pub fn readiness(id: u64) -> Option<(bool, bool, bool)> {
    let mut network = NETWORK.lock();
    network.pump();
    let socket = &network.sockets[network.index(id)?];
    if socket.kind == Kind::Udp {
        return Some((!socket.datagrams.is_empty(), true, false));
    }
    let read = match socket.state {
        State::Listen => !socket.pending.is_empty(),
        State::CloseWait | State::Closed => true,
        _ => !socket.stream.is_empty(),
    };
    let outstanding = socket.send_next.wrapping_sub(socket.send_acked) as usize;
    let write = matches!(socket.state, State::Established | State::CloseWait)
        && outstanding < socket.peer_window.min(socket.congestion_window)
        && socket.flights.len() < MAX_FLIGHTS;
    Some((read, write, matches!(socket.state, State::CloseWait | State::Closed)))
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn ipv4_and_transport_mutation_fuzz() {
        let mut network = Network::new();
        let socket = network.socket(1).unwrap();
        network.bind(socket, u64::from(LOOPBACK), 8080).unwrap();
        let mut seed = 0x9182_7364_5abc_def1u64;
        for i in 0..30_000 {
            let mut packet = [0u8; 160];
            for byte in &mut packet {
                seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
                *byte = seed as u8;
            }
            let length = 20 + (seed as usize % 141);
            packet[0] = if i % 4 == 0 { packet[0] } else { 0x45 };
            packet[2..4].copy_from_slice(&(length as u16).to_be_bytes());
            packet[6..8].copy_from_slice(if i % 5 == 0 { &[0x20, 0] } else { &[0x40, 0] });
            packet[8] = 64;
            packet[9] = [1, 6, 17][i % 3];
            packet[12..16].copy_from_slice(&LOOPBACK.to_be_bytes());
            packet[16..20].copy_from_slice(&LOOPBACK.to_be_bytes());
            if packet[9] == 17 && length >= 28 {
                packet[22..24].copy_from_slice(&8080u16.to_be_bytes());
                if i % 2 == 0 {
                    packet[24..26].copy_from_slice(&((length - 20) as u16).to_be_bytes());
                    packet[26..28].fill(0);
                }
            }
            if packet[9] == 6 && length >= 40 && i % 2 == 0 {
                packet[36..38].fill(0);
                let checksum = transport_checksum(LOOPBACK, LOOPBACK, 6, &packet[20..length]);
                packet[36..38].copy_from_slice(&checksum.to_be_bytes());
            }
            let header = usize::from(packet[0] & 15) * 4;
            if (20..=length).contains(&header) {
                packet[10..12].fill(0);
                let checksum = finish(sum(0, &packet[..header]));
                packet[10..12].copy_from_slice(&checksum.to_be_bytes());
            }
            let _ = network.receive_packet(&packet[..length]);
            assert!(network.sockets.iter().all(|s| s.datagrams.len() <= MAX_DATAGRAMS && s.stream.len() <= WINDOW));
        }
    }
}
