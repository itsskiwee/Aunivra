//! IPv4 loopback, UDP datagrams and TCP streams. Packets pass through the same
//! IPv4 and transport validation on both send and receive paths.
use alloc::{collections::VecDeque, vec::Vec};

const LOOPBACK: u32 = 0x7f00_0001;
const MTU: usize = 1500;
const WINDOW: usize = 8192;
const MAX_SOCKETS: usize = 256;
const MAX_DATAGRAMS: usize = 16;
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
        }
    }
}

pub struct Network {
    sockets: Vec<Socket>,
    packets: VecDeque<Vec<u8>>,
    next_id: u64,
    next_port: u16,
    sequence: u32,
    ping_reply: Option<u16>,
    ping_sequence: u16,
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

impl Network {
    pub const fn new() -> Self {
        Self {
            sockets: Vec::new(),
            packets: VecDeque::new(),
            next_id: 1,
            next_port: 49152,
            sequence: 0x1020_3040,
            ping_reply: None,
            ping_sequence: 0,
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
        if e.ip != 0 && !local_ip(e.ip) {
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
    fn ensure_local(&mut self, id: u64) -> Option<Address> {
        let i = self.index(id)?;
        if self.sockets[i].local.is_none() {
            self.bind(id, u64::from(LOOPBACK), 0)?;
        }
        let mut local = self.sockets[self.index(id)?].local?;
        if local.ip == 0 {
            local.ip = LOOPBACK;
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
        if !local_ip(remote.ip) || remote.port == 0 {
            return None;
        }
        let i = self.index(id)?;
        if self.sockets[i].state != State::New {
            return None;
        }
        self.ensure_local(id)?;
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
        if self.sockets[i].state == State::Established {
            Some(())
        } else {
            self.sockets[i].state = State::New;
            self.sockets[i].remote = None;
            None
        }
    }
    pub fn accept(&mut self, id: u64) -> Option<u64> {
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
        if !local_ip(src) || !local_ip(dst) || payload.len() + 20 > MTU || self.packets.len() >= 128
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
        self.packets.try_reserve(1).ok()?;
        self.packets.push_back(packet);
        Some(())
    }
    fn tcp_send(&mut self, id: u64, flags: u8, data: &[u8]) -> Option<()> {
        let i = self.index(id)?;
        let s = &self.sockets[i];
        let src = s.local?;
        let dst = s.remote?;
        let mut segment = bytes(20 + data.len())?;
        segment[..2].copy_from_slice(&src.port.to_be_bytes());
        segment[2..4].copy_from_slice(&dst.port.to_be_bytes());
        segment[4..8].copy_from_slice(&s.send_next.to_be_bytes());
        segment[8..12].copy_from_slice(&s.receive_next.to_be_bytes());
        segment[12] = 5 << 4;
        segment[13] = flags;
        segment[14..16].copy_from_slice(&((WINDOW - s.stream.len()) as u16).to_be_bytes());
        segment[20..].copy_from_slice(data);
        let checksum = transport_checksum(src.ip, dst.ip, 6, &segment);
        segment[16..18].copy_from_slice(&checksum.to_be_bytes());
        self.ip_send(src.ip, dst.ip, 6, &segment)?;
        let advance = data.len() as u32 + u32::from(flags & SYN != 0) + u32::from(flags & FIN != 0);
        self.sockets[i].send_next = self.sockets[i].send_next.wrapping_add(advance);
        Some(())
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
            let s = &mut self.sockets[i];
            s.receive_next = sequence.wrapping_add(1);
            s.send_acked = ack;
            s.peer_window = window;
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
            self.sockets[l].pending.push_back(id);
            self.sockets[i].send_acked = ack;
            self.sockets[i].peer_window = window;
            self.sockets[i].state = State::Established;
            return Some(());
        }
        if flags & SYN != 0 {
            return None;
        }
        let s = &mut self.sockets[i];
        if flags & ACK != 0 {
            if ack.wrapping_sub(s.send_acked) > s.send_next.wrapping_sub(s.send_acked) {
                return None;
            }
            s.send_acked = ack;
            s.peer_window = window;
        }
        if !body.is_empty() || flags & FIN != 0 {
            if sequence != s.receive_next || body.len() > WINDOW - s.stream.len() {
                return None;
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
        if !local_ip(src) || !local_ip(dst) {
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
        // Loopback is synchronous and lossless within the bounded packet queue.
        for _ in 0..256 {
            let Some(packet) = self.packets.pop_front() else {
                break;
            };
            let _ = self.receive_packet(&packet);
        }
    }

    pub fn send(&mut self, id: u64, data: &[u8], destination: u64) -> Option<usize> {
        let i = self.index(id)?;
        let kind = self.sockets[i].kind;
        let src = self.ensure_local(id)?;
        if kind == Kind::Udp {
            let dst = if destination == 0 {
                self.sockets[i].remote?
            } else {
                endpoint(destination >> 16, destination & 0xffff)?
            };
            if !local_ip(dst.ip) || dst.port == 0 || data.len() > MTU - 28 {
                return None;
            }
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
        let n = data
            .len()
            .min(MTU - 40)
            .min(s.peer_window.saturating_sub(outstanding));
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
}

// The scheduler owns descriptor references. Network state is serialized here.
use crate::sync::SpinLock;
static NETWORK: SpinLock<Network> = SpinLock::new(Network::new());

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
    let (n, source) = NETWORK.lock().peek(id, output)?;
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
