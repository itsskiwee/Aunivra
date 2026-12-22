//! Aunivra x86-64 userspace ABI v1.
#![no_std]

pub use aunivra_boot_protocol::{INPUT_EVENT_KEY, INPUT_KEY_PRESSED, InputEvent};
use core::arch::asm;
pub mod net_clients;
pub mod process_info;

pub const ABI_VERSION: u64 = 1;
pub const ERROR: u64 = u64::MAX;

/// Poll the foreground input queue. Errors include an unavailable device.
pub fn poll_input() -> Result<Option<InputEvent>, u64> {
    let mut event = InputEvent::default();
    match unsafe { syscall(2, &mut event as *mut _ as u64, 0, 0, 0).0 } {
        0 => Ok(Some(event)),
        1 => Ok(None),
        error => Err(error),
    }
}

pub fn abi_version() -> u64 {
    unsafe { syscall(30, 0, 0, 0, 0).0 }
}

/// Reserve anonymous, non-executable memory. Pages are committed on first use.
pub fn map(length: usize, writable: bool) -> Option<*mut u8> {
    let address = unsafe { syscall(31, length as u64, u64::from(writable), 0, 0).0 };
    (address != ERROR).then_some(address as *mut u8)
}

/// Commit one aligned 2 MiB private page. Allocation may fail on fragmented RAM.
pub fn map_large(writable: bool) -> Option<*mut u8> {
    let address = unsafe { syscall(73, u64::from(writable), 0, 0, 0).0 };
    (address != ERROR).then_some(address as *mut u8)
}

/// Map a readable file version privately. Offset must be page aligned.
/// Pages are populated on demand and the final partial page is zero-filled.
pub fn map_file(fd: u64, offset: usize, length: usize) -> Option<*mut u8> {
    let address = unsafe { syscall(78, fd, offset as u64, length as u64, 0).0 };
    (address != ERROR).then_some(address as *mut u8)
}

/// Map an immutable file version with demand-paged physical backing shared
/// across independent mappings. Writable protection is prohibited.
pub fn map_file_shared(fd: u64, offset: usize, length: usize) -> Option<*mut u8> {
    let address = unsafe { syscall(88, fd, offset as u64, length as u64, 0).0 };
    (address != ERROR).then_some(address as *mut u8)
}

/// Live shared file pages and cumulative cache hits.
pub fn shared_file_statistics() -> Option<[u64; 2]> {
    let mut values = [0u64; 2];
    let result = unsafe { syscall(89, values.as_mut_ptr() as u64, 0, 0, 0).0 };
    (result == 0).then_some(values)
}

pub const TRACE_SYSCALL: u64 = 1;
pub const TRACE_DISPATCH: u64 = 2;

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct TraceEvent {
    pub sequence: u64,
    pub tick: u64,
    pub kind: u64,
    pub pid: u64,
    pub value: u64,
}

/// Privileged. A nonzero mask starts a new trace. Zero stops it and preserves records.
pub fn configure_trace(mask: u64) -> bool {
    unsafe { syscall(90, mask, 0, 0, 0).0 == 0 }
}

/// Read the next retained trace record at or after a sequence, as privileged root.
pub fn trace_event(sequence: u64) -> Result<Option<TraceEvent>, u64> {
    let mut event = TraceEvent::default();
    match unsafe { syscall(91, sequence, &mut event as *mut _ as u64, 0, 0).0 } {
        ERROR => Err(ERROR),
        0 => Ok(None),
        _ => Ok(Some(event)),
    }
}

/// Cumulative timer, keyboard, mouse and NMI interrupt counts.
pub fn interrupt_statistics() -> Option<[u64; 4]> {
    let mut values = [0u64; 4];
    let result = unsafe { syscall(92, values.as_mut_ptr() as u64, 0, 0, 0).0 };
    (result == 0).then_some(values)
}

/// Release a page-aligned anonymous reservation or part of one.
pub fn unmap(address: *mut u8, length: usize) -> bool {
    unsafe { syscall(32, address as u64, length as u64, 0, 0).0 == 0 }
}

/// Change anonymous page access. Supported values are NONE, READ and READ|WRITE.
/// The address must be page aligned. Executable anonymous pages are prohibited.
pub const PROT_NONE: u64 = 0;
pub const PROT_READ: u64 = 1;
pub const PROT_WRITE: u64 = 2;
pub fn protect(address: *mut u8, length: usize, access: u64) -> bool {
    unsafe { syscall(76, address as u64, length as u64, access, 0).0 == 0 }
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct Statistics {
    pub processes: u64,
    pub threads: u64,
    pub heap_mapped_bytes: u64,
    pub switches: u64,
    pub syscalls: u64,
    pub syscall_cycles: u64,
    pub switch_cycles: u64,
    pub switch_samples: u64,
    pub process_owned_bytes: u64,
}

pub fn statistics() -> Option<Statistics> {
    let mut stats = Statistics::default();
    let result = unsafe { syscall(22, &mut stats as *mut _ as u64, 0, 0, 0).0 };
    (result == 0).then_some(stats)
}

/// Invoke the kernel with the v1 register convention.
///
/// # Safety
/// Pointer arguments and any requested operation must satisfy the syscall's
/// contract. Thread entry points must call `thread_exit` when finished.
#[inline]
pub unsafe fn syscall(number: u64, a: u64, b: u64, c: u64, d: u64) -> (u64, u64) {
    let mut result = number;
    let mut third = c;
    unsafe {
        asm!("int 0x80", inlateout("rax") result, in("rdi") a, in("rsi") b,
            inlateout("rdx") third, in("r10") d);
    }
    (result, third)
}

pub fn write(bytes: &[u8]) -> bool {
    let mut remaining = bytes;
    while !remaining.is_empty() {
        let count = write_fd(1, remaining);
        if count == 0 || count == ERROR || count > remaining.len() as u64 {
            return false;
        }
        remaining = &remaining[count as usize..];
    }
    true
}

pub fn exit(status: u64) -> ! {
    unsafe {
        syscall(0, status, 0, 0, 0);
    }
    loop {
        core::hint::spin_loop();
    }
}

pub fn process_id() -> u64 {
    unsafe { syscall(16, 0, 0, 0, 0).0 }
}
pub fn thread_id() -> u64 {
    unsafe { syscall(16, 1, 0, 0, 0).0 }
}
pub fn parent_id() -> u64 {
    unsafe { syscall(16, 2, 0, 0, 0).0 }
}
pub fn yield_now() {
    unsafe {
        syscall(9, 0, 0, 0, 0);
    }
}
pub fn sleep(ticks: u64) {
    unsafe {
        syscall(10, ticks, 0, 0, 0);
    }
}

/// Monotonic nanoseconds since the kernel clock was initialized.
pub fn monotonic_ns() -> u64 {
    unsafe { syscall(69, 0, 0, 0, 0).0 }
}

/// Clock resolution in nanoseconds. The PIT fallback has 10 ms resolution.
pub fn clock_resolution_ns() -> u64 {
    unsafe { syscall(70, 0, 0, 0, 0).0 }
}

/// Unix time in nanoseconds, or None if the firmware clock was unavailable.
/// The PC firmware clock is assumed to be set to UTC.
pub fn unix_ns() -> Option<u64> {
    let value = unsafe { syscall(75, 0, 0, 0, 0).0 };
    (value != ERROR).then_some(value)
}

/// Creation, modification, access and metadata-change times in Unix nanoseconds.
#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct FileTimes {
    pub created: u64,
    pub modified: u64,
    pub accessed: u64,
    pub changed: u64,
}

pub fn file_times(path: &[u8]) -> Option<FileTimes> {
    let mut times = FileTimes::default();
    let result = unsafe {
        syscall(
            74,
            path.as_ptr() as u64,
            path.len() as u64,
            &mut times as *mut _ as u64,
            0,
        )
        .0
    };
    (result == 0).then_some(times)
}

/// The entry point must finish with `thread_exit`.
pub unsafe fn thread_create(entry: extern "C" fn(u64) -> !, argument: u64) -> u64 {
    unsafe { syscall(13, entry as usize as u64, argument, 0, 0).0 }
}
pub fn thread_exit(status: u64) -> ! {
    unsafe {
        syscall(14, status, 0, 0, 0);
    }
    loop {
        core::hint::spin_loop();
    }
}
pub fn thread_join(id: u64) -> u64 {
    unsafe { syscall(15, id, 0, 0, 0).0 }
}

pub fn spawn(path: &[u8]) -> u64 {
    unsafe { syscall(11, path.as_ptr() as u64, path.len() as u64, 0, 0).0 }
}
pub fn wait(id: u64) -> u64 {
    unsafe { syscall(12, id, 0, 0, 0).0 }
}
pub fn mutex() -> u64 {
    unsafe { syscall(18, 0, 0, 0, 0).0 }
}
pub fn semaphore(count: u64) -> u64 {
    unsafe { syscall(18, 1, count, 0, 0).0 }
}
pub fn lock(id: u64) -> u64 {
    unsafe { syscall(19, id, 0, 0, 0).0 }
}
pub fn unlock(id: u64) -> u64 {
    unsafe { syscall(20, id, 0, 0, 0).0 }
}
pub fn close_sync(id: u64) -> u64 {
    unsafe { syscall(21, id, 0, 0, 0).0 }
}
pub fn send(pid: u64, bytes: &[u8]) -> u64 {
    unsafe { syscall(26, pid, bytes.as_ptr() as u64, bytes.len() as u64, 0).0 }
}
/// Receive up to 64 bytes. The result contains the length and sender PID.
pub fn receive(bytes: &mut [u8]) -> (u64, u64) {
    unsafe { syscall(27, bytes.as_mut_ptr() as u64, bytes.len() as u64, 0, 0) }
}

/// Reserve a zeroed range shared with children created by fork.
pub fn map_shared(length: usize, writable: bool) -> Option<*mut u8> {
    let flags = u64::from(writable) | 2;
    let address = unsafe { syscall(31, length as u64, flags, 0, 0).0 };
    (address != ERROR).then_some(address as *mut u8)
}

/// Fork a single-threaded process. The child receives zero.
pub fn fork() -> u64 {
    unsafe { syscall(33, 0, 0, 0, 0).0 }
}

/// Read or write up to 1024 bytes. Pipe operations wait when necessary.
pub fn read_fd(fd: u64, bytes: &mut [u8]) -> u64 {
    unsafe { syscall(34, fd, bytes.as_mut_ptr() as u64, bytes.len() as u64, 0).0 }
}

pub fn write_fd(fd: u64, bytes: &[u8]) -> u64 {
    unsafe { syscall(35, fd, bytes.as_ptr() as u64, bytes.len() as u64, 0).0 }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct IoVector { address: u64, length: u64 }

/// Read into up to 16 buffers of at most 1024 bytes each. A short read is possible.
pub fn read_vectored(fd: u64, buffers: &mut [&mut [u8]]) -> u64 {
    if buffers.len() > 16 || buffers.iter().any(|b| b.len() > 1024) { return ERROR; }
    let mut vectors = [IoVector { address: 0, length: 0 }; 16];
    for (vector, buffer) in vectors.iter_mut().zip(buffers.iter_mut()) {
        *vector = IoVector { address: buffer.as_mut_ptr() as u64, length: buffer.len() as u64 };
    }
    unsafe { syscall(95, fd, vectors.as_ptr() as u64, buffers.len() as u64, 0).0 }
}

/// Write from up to 16 buffers of at most 1024 bytes each. A short write is possible.
pub fn write_vectored(fd: u64, buffers: &[&[u8]]) -> u64 {
    if buffers.len() > 16 || buffers.iter().any(|b| b.len() > 1024) { return ERROR; }
    let mut vectors = [IoVector { address: 0, length: 0 }; 16];
    for (vector, buffer) in vectors.iter_mut().zip(buffers.iter()) {
        *vector = IoVector { address: buffer.as_ptr() as u64, length: buffer.len() as u64 };
    }
    unsafe { syscall(96, fd, vectors.as_ptr() as u64, buffers.len() as u64, 0).0 }
}

pub fn pipe() -> Option<(u64, u64)> {
    let mut ends = [0u64; 2];
    let result = unsafe { syscall(36, ends.as_mut_ptr() as u64, 0, 0, 0).0 };
    (result == 0).then_some((ends[0], ends[1]))
}

pub fn close(fd: u64) -> bool {
    unsafe { syscall(37, fd, 0, 0, 0).0 == 0 }
}
pub fn duplicate(fd: u64, target: Option<u64>) -> u64 {
    unsafe { syscall(38, fd, target.unwrap_or(ERROR), 0, 0).0 }
}

pub const POLL_READ: u16 = 1;
pub const POLL_WRITE: u16 = 2;
pub const POLL_ERROR: u16 = 4;
pub const POLL_HANGUP: u16 = 8;
pub const POLL_INVALID: u16 = 16;

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct PollFd {
    pub fd: u64,
    pub events: u16,
    pub revents: u16,
    reserved: u32,
}

impl PollFd {
    pub fn new(fd: u64, events: u16) -> Self {
        Self { fd, events, revents: 0, reserved: 0 }
    }
}

/// Check up to 64 descriptors without blocking. Returns the number with events.
pub fn poll(descriptors: &mut [PollFd]) -> u64 {
    unsafe { syscall(77, descriptors.as_mut_ptr() as u64, descriptors.len() as u64, 0, 0).0 }
}

pub const READ: u64 = 1;
pub const WRITE: u64 = 2;
pub const CREATE: u64 = 4;
pub const TRUNCATE: u64 = 8;
pub const EXCLUSIVE: u64 = 16;

pub fn open(path: &[u8], flags: u64, mode: u64) -> u64 {
    unsafe { syscall(41, path.as_ptr() as u64, path.len() as u64, flags, mode).0 }
}
/// Set the shared file offset to an absolute byte position.
pub fn seek(fd: u64, offset: u64) -> bool {
    unsafe { syscall(42, fd, offset, 0, 0).0 == offset }
}
pub fn mkdir(path: &[u8], mode: u64) -> bool {
    unsafe { syscall(43, path.as_ptr() as u64, path.len() as u64, mode, 0).0 == 0 }
}
pub fn remove(path: &[u8], directory: bool) -> bool {
    unsafe {
        syscall(
            44,
            path.as_ptr() as u64,
            path.len() as u64,
            u64::from(directory),
            0,
        )
        .0 == 0
    }
}
#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct FileStat {
    pub size: u64,
    pub mode: u64,
    pub kind: u64,
    pub owner: u64,
}
/// Return total and used VFS bytes, then total and used node slots.
/// The shared pool includes files kept open after unlink.
pub fn filesystem_capacity(path: &[u8]) -> Option<[u64; 4]> {
    let mut capacity = [0u64; 4];
    let result = unsafe { syscall(97, path.as_ptr() as u64, path.len() as u64, capacity.as_mut_ptr() as u64, 0).0 };
    (result == 0).then_some(capacity)
}

/// Check in-memory VFS metadata. Requires root and the audit capability.
pub fn check_filesystem() -> bool {
    unsafe { syscall(98, 0, 0, 0, 0).0 == 0 }
}

pub fn stat(path: &[u8]) -> Option<FileStat> {
    let mut stat = FileStat::default();
    let result = unsafe {
        syscall(
            45,
            path.as_ptr() as u64,
            path.len() as u64,
            &mut stat as *mut _ as u64,
            0,
        )
        .0
    };
    (result == 0).then_some(stat)
}
pub fn chmod(path: &[u8], mode: u64) -> bool {
    unsafe { syscall(46, path.as_ptr() as u64, path.len() as u64, mode, 0).0 == 0 }
}
/// List direct children as newline-separated names. Directories end in `/`.
pub fn list(path: &[u8], output: &mut [u8]) -> u64 {
    unsafe {
        syscall(
            47,
            path.as_ptr() as u64,
            path.len() as u64,
            output.as_mut_ptr() as u64,
            output.len() as u64,
        )
        .0
    }
}
pub fn user_id() -> u64 {
    unsafe { syscall(48, 0, 0, 0, 0).0 }
}

fn startup_blob<'a>(
    arguments: &[&str],
    environment: &[&str],
    storage: &'a mut [u8; 4096],
) -> Option<&'a [u8]> {
    if arguments.len() > 16 || environment.len() > 16 {
        return None;
    }
    storage[..2].copy_from_slice(&(arguments.len() as u16).to_le_bytes());
    storage[2..4].copy_from_slice(&(environment.len() as u16).to_le_bytes());
    let mut offset: usize = 4;
    for value in arguments.iter().chain(environment) {
        if value.as_bytes().contains(&0) {
            return None;
        }
        let end = offset.checked_add(value.len())?.checked_add(1)?;
        if end > storage.len() {
            return None;
        }
        storage[offset..end - 1].copy_from_slice(value.as_bytes());
        storage[end - 1] = 0;
        offset = end;
    }
    Some(&storage[..offset])
}

/// Start a child with explicit arguments and environment entries.
pub fn spawn_with(path: &[u8], arguments: &[&str], environment: &[&str]) -> u64 {
    let mut storage = [0u8; 4096];
    let Some(blob) = startup_blob(arguments, environment, &mut storage) else {
        return ERROR;
    };
    unsafe {
        syscall(
            39,
            path.as_ptr() as u64,
            path.len() as u64,
            blob.as_ptr() as u64,
            blob.len() as u64,
        )
        .0
    }
}

/// Replace this single-threaded process. A successful call never returns.
pub fn exec_with(path: &[u8], arguments: &[&str], environment: &[&str]) -> u64 {
    let mut storage = [0u8; 4096];
    let Some(blob) = startup_blob(arguments, environment, &mut storage) else {
        return ERROR;
    };
    unsafe {
        syscall(
            40,
            path.as_ptr() as u64,
            path.len() as u64,
            blob.as_ptr() as u64,
            blob.len() as u64,
        )
        .0
    }
}

/// Change identity when running as root.
pub fn set_user_id(uid: u64) -> bool {
    unsafe { syscall(49, uid, 0, 0, 0).0 == 0 }
}

pub fn group_id() -> u64 {
    unsafe { syscall(79, 0, 0, 0, 0).0 }
}

pub fn set_group_id(gid: u64) -> bool {
    unsafe { syscall(80, gid, 0, 0, 0).0 == 0 }
}

pub fn file_group(path: &[u8]) -> Option<u64> {
    let value = unsafe { syscall(82, path.as_ptr() as u64, path.len() as u64, 0, 0).0 };
    (value != ERROR).then_some(value)
}

pub fn set_file_group(path: &[u8], gid: u64) -> bool {
    unsafe { syscall(83, path.as_ptr() as u64, path.len() as u64, gid, 0).0 == 0 }
}

/// Commit the mounted persistent data volume.
pub fn sync() -> bool {
    unsafe { syscall(50, 0, 0, 0, 0).0 == 0 }
}

#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
pub struct PciDevice {
    pub vendor: u16,
    pub device: u16,
    pub bus: u8,
    pub slot: u8,
    pub function: u8,
    pub class: u8,
    pub subclass: u8,
    pub interface: u8,
    pub revision: u8,
    pub header: u8,
}
pub fn pci_count() -> usize {
    unsafe { syscall(52, 0, 0, 0, 0).0 as usize }
}
pub fn pci_device(index: usize) -> Option<PciDevice> {
    let mut device = PciDevice::default();
    let result = unsafe { syscall(51, index as u64, &mut device as *mut _ as u64, 0, 0).0 };
    (result == 0).then_some(device)
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct BlockCacheStatistics {
    pub hits: u64,
    pub misses: u64,
    pub capacity_sectors: u64,
}
pub fn block_cache_statistics() -> Option<BlockCacheStatistics> {
    let mut stats = BlockCacheStatistics::default();
    let result = unsafe { syscall(64, &mut stats as *mut _ as u64, 0, 0, 0).0 };
    (result == 0).then_some(stats)
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct MemoryPressureStatistics {
    pub free_bytes: u64,
    pub reserve_bytes: u64,
    pub denied_user_pages: u64,
}
pub fn memory_pressure_statistics() -> Option<MemoryPressureStatistics> {
    let mut stats = MemoryPressureStatistics::default();
    let result = unsafe { syscall(65, &mut stats as *mut _ as u64, 0, 0, 0).0 };
    (result == 0).then_some(stats)
}

pub const LOOPBACK: u32 = 0x7f00_0001;
pub const UDP_MAX_PAYLOAD: usize = 1024;

/// Configure the first network interface using host-order IPv4 values.
pub fn configure_network(address: u32, mask: u32, gateway: u32) -> bool {
    let config = [address, mask, gateway];
    unsafe { syscall(66, config.as_ptr() as u64, 0, 0, 0).0 == 0 }
}

pub fn network_mac() -> Option<[u8; 6]> {
    let mut mac = [0; 6];
    (unsafe { syscall(67, mac.as_mut_ptr() as u64, 0, 0, 0).0 } == 0).then_some(mac)
}

/// Return the socket state, with 4 indicating an established TCP connection.
pub fn socket_state(fd: u64) -> Option<u64> {
    let state = unsafe { syscall(68, fd, 0, 0, 0).0 };
    (state != ERROR).then_some(state)
}

#[repr(C)]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub address: u32,
    pub port: u16,
    pub reserved: u16,
}

#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
pub struct NetworkStatistics {
    pub rx_packets: u64,
    pub rx_bytes: u64,
    pub rx_dropped: u64,
    pub tx_packets: u64,
    pub tx_bytes: u64,
    pub tx_dropped: u64,
}

/// Cumulative counters for the Ethernet interface, or None without a device.
pub fn network_statistics() -> Option<NetworkStatistics> {
    let mut stats = NetworkStatistics::default();
    let result = unsafe { syscall(87, &mut stats as *mut _ as u64, 0, 0, 0).0 };
    (result == 0).then_some(stats)
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct NetworkDiagnostics {
    pub configured: u64,
    pub address: u64,
    pub mask: u64,
    pub gateway: u64,
    pub sockets: u64,
    pub neighbors: u64,
    pub pending_packets: u64,
    pub pending_pings: u64,
}

pub fn network_diagnostics() -> Option<NetworkDiagnostics> {
    let mut info = NetworkDiagnostics::default();
    (unsafe { syscall(99, &mut info as *mut _ as u64, 0, 0, 0).0 } == 0).then_some(info)
}

/// Create a nonblocking IPv4 datagram socket.
pub fn udp_socket() -> u64 {
    unsafe { syscall(53, 2, 2, 0, 0).0 }
}
pub fn bind_udp(fd: u64, address: u32, port: u16) -> bool {
    bind_socket(fd, address, port)
}
pub fn bind_socket(fd: u64, address: u32, port: u16) -> bool {
    unsafe { syscall(54, fd, u64::from(address), u64::from(port), 0).0 == 0 }
}
pub fn send_to(fd: u64, bytes: &[u8], destination: Endpoint) -> u64 {
    let endpoint = (u64::from(destination.address) << 16) | u64::from(destination.port);
    unsafe { syscall(55, fd, bytes.as_ptr() as u64, bytes.len() as u64, endpoint).0 }
}
/// Receive one datagram, returning ERROR when the queue is empty.
pub fn receive_from(fd: u64, bytes: &mut [u8], source: &mut Endpoint) -> u64 {
    unsafe {
        syscall(
            56,
            fd,
            bytes.as_mut_ptr() as u64,
            bytes.len() as u64,
            source as *mut _ as u64,
        )
        .0
    }
}
pub fn ping_loopback(address: u32) -> bool {
    unsafe { syscall(57, u64::from(address), 0, 0, 0).0 == 0 }
}

/// Send an ICMP echo request and return its round-trip time in nanoseconds.
/// The kernel times out unanswered requests after three seconds.
pub fn ping(address: u32) -> Option<u64> {
    let ticket = unsafe { syscall(93, u64::from(address), 0, 0, 0).0 };
    if ticket == ERROR { return None; }
    loop {
        match unsafe { syscall(94, ticket, 0, 0, 0).0 } {
            ERROR => return None,
            0 => sleep(1),
            elapsed => return Some(elapsed - 1),
        }
    }
}
/// Create a nonblocking IPv4 stream socket.
pub fn tcp_socket() -> u64 {
    unsafe { syscall(53, 2, 1, 0, 0).0 }
}
pub fn connect_tcp(fd: u64, address: u32, port: u16) -> bool {
    unsafe { syscall(60, fd, u64::from(address), u64::from(port), 0).0 == 0 }
}
pub fn listen_tcp(fd: u64, backlog: u64) -> bool {
    unsafe { syscall(61, fd, backlog, 0, 0).0 == 0 }
}
/// Return ERROR when no connection is pending.
pub fn accept_tcp(fd: u64) -> u64 {
    unsafe { syscall(62, fd, 0, 0, 0).0 }
}
pub fn send_stream(fd: u64, bytes: &[u8]) -> u64 {
    unsafe { syscall(55, fd, bytes.as_ptr() as u64, bytes.len() as u64, 0).0 }
}
/// Return zero at end of stream and ERROR when no data is available.
pub fn receive_stream(fd: u64, bytes: &mut [u8]) -> u64 {
    unsafe { syscall(56, fd, bytes.as_mut_ptr() as u64, bytes.len() as u64, 0).0 }
}
pub fn shutdown_tcp(fd: u64) -> bool {
    unsafe { syscall(63, fd, 0, 0, 0).0 == 0 }
}

pub const FEATURE_RDRAND: u64 = 1;
pub const FEATURE_SMEP: u64 = 2;
pub const FEATURE_SMAP: u64 = 4;
pub const FEATURE_UMIP: u64 = 8;
pub const FEATURE_NX: u64 = 16;
pub const FEATURE_WRITE_PROTECT: u64 = 32;
/// Hardware availability only. The random syscall currently uses RDRAND.
pub const FEATURE_RDSEED: u64 = 64;
pub fn security_features() -> u64 {
    unsafe { syscall(59, 0, 0, 0, 0).0 }
}
/// Fill at most 256 bytes using the CPU random source.
pub fn random_bytes(output: &mut [u8]) -> bool {
    unsafe { syscall(58, output.as_mut_ptr() as u64, output.len() as u64, 0, 0).0 == 0 }
}

/// Root-only security event history. A zero result means no record is available.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct SecurityEvent {
    pub sequence: u64,
    pub tick: u64,
    pub kind: u64,
    pub pid: u64,
    pub detail: u64,
    pub suppressed: u64,
}

pub fn security_event(sequence: u64) -> Result<Option<SecurityEvent>, ()> {
    let mut event = SecurityEvent::default();
    let result = unsafe { syscall(81, sequence, &mut event as *mut _ as u64, 0, 0).0 };
    if result == ERROR { Err(()) } else if result == 0 { Ok(None) } else { Ok(Some(event)) }
}

pub const CAP_IDENTITY: u64 = 1;
pub const CAP_NETWORK: u64 = 2;
pub const CAP_AUDIT: u64 = 4;
pub const CAP_RESOURCES: u64 = 8;

pub fn capabilities() -> u64 {
    unsafe { syscall(86, 0, 0, 0, 0).0 }
}

/// Irreversibly remove capabilities from this process and its future children.
pub fn restrict_capabilities(keep: u64) -> bool {
    unsafe { syscall(85, keep, 0, 0, 0).0 == 0 }
}

/// Restrict the permitted syscall bitmap. Bit zero must remain set for exit.
pub fn restrict_syscalls(low: u64, high: u64) -> bool {
    unsafe { syscall(84, low, high, 0, 0).0 == 0 }
}
