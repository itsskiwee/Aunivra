#![no_std]
#![no_main]
mod syscall_fuzz;
use aunivra_user_sdk as sdk;
use core::{
    arch::{asm, global_asm, x86_64::__cpuid},
    panic::PanicInfo,
    sync::atomic::{AtomicU8, AtomicU64, Ordering},
};

static FLAGS: [AtomicU8; 2] = [AtomicU8::new(0), AtomicU8::new(0)];
static OBJECT: AtomicU64 = AtomicU64::new(0);
static STARTED: AtomicU8 = AtomicU8::new(0);
static LOCK_READY: AtomicU8 = AtomicU8::new(0);
static LOCKS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

unsafe extern "C" {
    fn simd_spin(value: u64, own: *const AtomicU8, other: *const AtomicU8, mode: u64) -> u64;
}

// Each worker keeps state in the indicated CPU registers while waiting for
// the other worker. Neither worker makes syscalls inside the loop.
global_asm!(
    ".global simd_spin",
    "simd_spin:",
    "cmp rcx, 0",
    "je 2f",
    "movq xmm0, rdi",
    "cmp rcx, 2",
    "jne 3f",
    "vinsertf128 ymm0, ymm0, xmm0, 1",
    "jmp 3f",
    "2:",
    "push rdi",
    "fild qword ptr [rsp]",
    "3:",
    "mov byte ptr [rsi], 1",
    "4:",
    "cmp byte ptr [rdx], 0",
    "jne 5f",
    "pause",
    "jmp 4b",
    "5:",
    "cmp rcx, 0",
    "je 6f",
    "movq rax, xmm0",
    "cmp rax, rdi",
    "jne 9f",
    "cmp rcx, 2",
    "jne 8f",
    "vextractf128 xmm1, ymm0, 1",
    "movq rax, xmm1",
    "cmp rax, rdi",
    "jne 9f",
    "vzeroupper",
    "jmp 8f",
    "6:",
    "fistp qword ptr [rsp]",
    "pop rax",
    "cmp rax, rdi",
    "jne 9f",
    "8:",
    "xor eax, eax",
    "ret",
    "9:",
    "mov eax, 1",
    "ret",
);

extern "C" fn worker(arg: u64) -> ! {
    let index = (arg & 1) as usize;
    let mode = arg >> 1;
    let value = 100 + index as u64;
    let result = unsafe { simd_spin(value, &FLAGS[index], &FLAGS[1 - index], mode) };
    sdk::thread_exit(result)
}

extern "C" fn lock_worker(_: u64) -> ! {
    STARTED.store(1, Ordering::Release);
    let object = OBJECT.load(Ordering::Acquire);
    let result = sdk::lock(object);
    if result == 0 {
        sdk::unlock(object);
    }
    sdk::thread_exit(result)
}

extern "C" fn sleeper(_: u64) -> ! {
    STARTED.store(1, Ordering::Release);
    sdk::sleep(1000);
    sdk::thread_exit(0)
}

extern "C" fn lock_cycle_worker(index: u64) -> ! {
    let index = index as usize;
    let first = LOCKS[index].load(Ordering::Acquire);
    let second = LOCKS[1 - index].load(Ordering::Acquire);
    if sdk::lock(first) != 0 {
        sdk::thread_exit(2);
    }
    LOCK_READY.fetch_add(1, Ordering::Release);
    while LOCK_READY.load(Ordering::Acquire) != 2 {
        sdk::yield_now();
    }
    let result = sdk::lock(second);
    if result == 0 {
        sdk::unlock(second);
    }
    sdk::unlock(first);
    sdk::thread_exit(if result == sdk::ERROR { 1 } else { 0 });
}

fn deadlock_test() {
    LOCK_READY.store(0, Ordering::Release);
    let locks = [sdk::mutex(), sdk::mutex()];
    check(locks.iter().all(|&id| id != sdk::ERROR));
    for i in 0..2 {
        LOCKS[i].store(locks[i], Ordering::Release);
    }
    let threads = unsafe { [sdk::thread_create(lock_cycle_worker, 0), sdk::thread_create(lock_cycle_worker, 1)] };
    check(threads.iter().all(|&id| id != sdk::ERROR));
    let results = [sdk::thread_join(threads[0]), sdk::thread_join(threads[1])];
    check((results == [0, 1]) || (results == [1, 0]));
    check(locks.iter().all(|&id| sdk::close_sync(id) == 0));
}

fn avx_available() -> bool {
    let f = __cpuid(1);
    if f.ecx & ((1 << 27) | (1 << 28)) != (1 << 27) | (1 << 28) {
        return false;
    }
    let low: u32;
    unsafe {
        asm!("xgetbv", in("ecx") 0u32, out("eax") low, out("edx") _);
    }
    low & 7 == 7
}

fn check(condition: bool) {
    if !condition {
        sdk::write(b"SCHED_TEST_FAIL\n");
        sdk::exit(1);
    }
}

fn memory_test() {
    const PAGE: usize = 4096;
    check(sdk::abi_version() == 1);
    let p = sdk::map(3 * PAGE, true).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    let s = sdk::map_shared(PAGE, true).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    unsafe {
        check(p.read_volatile() == 0);
        p.write_volatile(33);
        p.add(2 * PAGE).write_volatile(55);
        s.write_volatile(11);
    }
    check(sdk::unmap(unsafe { p.add(PAGE) }, PAGE));
    let hole = sdk::map(PAGE, true).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    check(hole == unsafe { p.add(PAGE) });
    // The kernel writes into this untouched lazy page during receive.
    check(sdk::send(sdk::process_id(), b"memory") == 0);
    let (length, _) = unsafe { sdk::syscall(27, hole as u64, 64, 0, 0) };
    check(length == 6);
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        unsafe {
            p.write_volatile(99);
            s.write_volatile(22);
        }
        sdk::exit(7);
    }
    check(sdk::wait(child) == 7);
    unsafe {
        check(p.read_volatile() == 33);
        check(p.add(2 * PAGE).read_volatile() == 55);
        check(s.read_volatile() == 22);
        check((hole as *const u8).read_volatile() == b'm');
    }
    check(sdk::unmap(p, PAGE));
    check(sdk::unmap(hole, PAGE));
    check(sdk::unmap(unsafe { p.add(2 * PAGE) }, PAGE));
    check(sdk::unmap(s, PAGE));
    check(!sdk::unmap(s, PAGE));
}

fn pipe_test() {
    let Some((read, write)) = sdk::pipe() else {
        check(false);
        return;
    };
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        check(sdk::close(write));
        check(sdk::duplicate(read, Some(0)) == 0);
        check(sdk::close(read));
        let mut bytes = [0u8; 1024];
        let mut total = 0;
        loop {
            let n = sdk::read_fd(0, &mut bytes);
            check(n != sdk::ERROR);
            if n == 0 {
                break;
            }
            check(bytes[..n as usize].iter().all(|&b| b == 0x5a));
            total += n;
        }
        check(total == 6144);
        sdk::exit(0);
    }
    check(sdk::close(read));
    let bytes = [0x5a; 1024];
    for _ in 0..6 {
        check(sdk::write_fd(write, &bytes) == 1024);
    }
    check(sdk::close(write));
    check(sdk::wait(child) == 0);
    let Some((read, write)) = sdk::pipe() else {
        check(false);
        return;
    };
    check(sdk::close(read));
    check(sdk::write_fd(write, b"x") == sdk::ERROR);
    check(sdk::close(write));
}

fn filesystem_test() {
    let dir = b"/tmp/scheduler-test";
    let path = b"/tmp/scheduler-test/data";
    check(sdk::user_id() == 0);
    check(sdk::mkdir(dir, 0o755));
    let fd = sdk::open(
        path,
        sdk::READ | sdk::WRITE | sdk::CREATE | sdk::EXCLUSIVE,
        0o600,
    );
    check(fd != sdk::ERROR);
    check(sdk::write_fd(fd, b"abcdef") == 6);
    check(sdk::seek(fd, 3));
    let copy = sdk::duplicate(fd, None);
    check(copy != sdk::ERROR);
    let mut bytes = [0u8; 8];
    check(sdk::read_fd(copy, &mut bytes[..2]) == 2 && &bytes[..2] == b"de");
    check(sdk::close(copy));
    let stat = sdk::stat(path).unwrap_or_else(|| {
        check(false);
        sdk::FileStat::default()
    });
    check(stat.kind == 1 && stat.size == 6 && stat.mode == 0o600 && stat.owner == 0);
    let count = sdk::list(dir, &mut bytes);
    check(count == 5 && &bytes[..5] == b"data\n");
    check(sdk::mkdir(b"/tmp/scheduler-test/private", 0o700));
    let visible = sdk::open(b"/tmp/visible", sdk::WRITE | sdk::CREATE, 0o644);
    check(visible != sdk::ERROR && sdk::close(visible));
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        check(sdk::set_user_id(1000) && sdk::user_id() == 1000);
        check(sdk::open(path, sdk::READ, 0) == sdk::ERROR);
        check(sdk::open(b"/tmp/scheduler-test/private/../../visible", sdk::READ, 0) == sdk::ERROR);
        let visible = sdk::open(b"/tmp/scheduler-test/../visible", sdk::READ, 0);
        check(visible != sdk::ERROR && sdk::close(visible));
        check(!sdk::chmod(path, 0o666) && !sdk::set_user_id(0));
        check(sdk::open(b"/tmp/forbidden", sdk::READ, 0) == sdk::ERROR);
        let own = sdk::open(b"/tmp/owned", sdk::WRITE | sdk::CREATE, 0o600);
        check(own != sdk::ERROR && sdk::close(own));
        sdk::exit(0);
    }
    check(sdk::wait(child) == 0);
    check(sdk::remove(b"/tmp/owned", false));
    check(sdk::chmod(path, 0o644));
    check(sdk::remove(path, false));
    check(sdk::stat(path).is_none());
    check(sdk::seek(fd, 0));
    check(sdk::read_fd(fd, &mut bytes) == 6 && &bytes[..6] == b"abcdef");
    check(sdk::close(fd));
    check(sdk::remove(b"/tmp/visible", false));
    check(sdk::remove(b"/tmp/scheduler-test/private", true));
    check(sdk::remove(dir, true));
}

fn network_test() {
    let count = sdk::pci_count();
    check(count > 0 && count <= 256 * 32 * 8);
    let first = sdk::pci_device(0).unwrap_or_else(|| {
        check(false);
        sdk::PciDevice::default()
    });
    check(first.vendor != 0xffff);
    check(sdk::pci_device(count).is_none());
    check(sdk::ping_loopback(sdk::LOOPBACK));
    check(!sdk::ping_loopback(0x0a00_020f));
    let server = sdk::udp_socket();
    let client = sdk::udp_socket();
    check(server != sdk::ERROR && client != sdk::ERROR);
    check(sdk::bind_udp(server, sdk::LOOPBACK, 7777));
    check(!sdk::bind_udp(client, sdk::LOOPBACK, 7777));
    let destination = sdk::Endpoint {
        address: sdk::LOOPBACK,
        port: 7777,
        reserved: 0,
    };
    let mut source = sdk::Endpoint::default();
    let mut data = [0u8; 16];
    check(sdk::receive_from(server, &mut data, &mut source) == sdk::ERROR);
    check(sdk::send_to(client, b"hello", destination) == 5);
    check(sdk::receive_from(server, &mut data, &mut source) == 5 && &data[..5] == b"hello");
    check(source.address == sdk::LOOPBACK && source.port >= 49152);
    check(sdk::send_to(server, b"reply", source) == 5);
    check(sdk::receive_from(client, &mut data, &mut source) == 5 && &data[..5] == b"reply");
    check(source.port == 7777);
    check(sdk::close(client) && sdk::close(server));

    let listener = sdk::tcp_socket();
    check(listener != sdk::ERROR && sdk::bind_udp(listener, sdk::LOOPBACK, 7778));
    check(sdk::listen_tcp(listener, 4));
    check(sdk::accept_tcp(listener) == sdk::ERROR);
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        check(sdk::close(listener));
        let client = sdk::tcp_socket();
        check(client != sdk::ERROR && sdk::connect_tcp(client, sdk::LOOPBACK, 7778));
        check(sdk::send_to(client, b"hello", sdk::Endpoint::default()) == 5);
        let mut signal = [0u8; 8];
        let (n, _) = sdk::receive(&mut signal);
        check(n == 2 && &signal[..2] == b"ok");
        check(sdk::receive_from(client, &mut signal, &mut sdk::Endpoint::default()) == 5);
        check(&signal[..5] == b"world" && sdk::shutdown_tcp(client) && sdk::close(client));
        sdk::exit(0);
    }
    let mut connection = sdk::ERROR;
    for _ in 0..1000 {
        connection = sdk::accept_tcp(listener);
        if connection != sdk::ERROR {
            break;
        }
        sdk::yield_now();
    }
    check(connection != sdk::ERROR);
    let mut stream = [0u8; 16];
    let mut n = sdk::ERROR;
    for _ in 0..1000 {
        n = sdk::receive_from(connection, &mut stream, &mut source);
        if n != sdk::ERROR {
            break;
        }
        sdk::yield_now();
    }
    check(n == 5 && &stream[..5] == b"hello");
    check(sdk::send_to(connection, b"world", sdk::Endpoint::default()) == 5);
    check(sdk::send(child, b"ok") == 0 && sdk::wait(child) == 0);
    check(sdk::receive_from(connection, &mut stream, &mut source) == 0);
    check(sdk::shutdown_tcp(connection) && sdk::close(connection) && sdk::close(listener));
}

fn security_test() {
    let features = sdk::security_features();
    check(features & !7 == 0);
    let mut bytes = [0u8; 32];
    if features & sdk::FEATURE_RDRAND != 0 {
        check(sdk::random_bytes(&mut bytes));
        check(bytes.iter().any(|&b| b != 0));
    } else {
        check(!sdk::random_bytes(&mut bytes));
    }
    let mut oversized = [0u8; 257];
    check(!sdk::random_bytes(&mut oversized));
}

fn pci_test() {
    let count = sdk::pci_count();
    check(count > 0 && count < 256);
    let mut bridge = false;
    for index in 0..count {
        let device = sdk::pci_device(index).unwrap_or_else(|| {
            check(false);
            sdk::PciDevice::default()
        });
        check(device.vendor != 0xffff && device.slot < 32 && device.function < 8);
        bridge |= device.class == 6;
    }
    check(bridge && sdk::pci_device(count).is_none());
}

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    for mode in 0..=if avx_available() { 2 } else { 1 } {
        FLAGS[0].store(0, Ordering::Release);
        FLAGS[1].store(0, Ordering::Release);
        let a = unsafe { sdk::thread_create(worker, mode * 2) };
        let b = unsafe { sdk::thread_create(worker, mode * 2 + 1) };
        check(a != sdk::ERROR && b != sdk::ERROR);
        check(sdk::thread_join(a) == 0 && sdk::thread_join(b) == 0);
    }
    for object in [sdk::mutex(), sdk::semaphore(0)] {
        check(object != sdk::ERROR);
        OBJECT.store(object, Ordering::Release);
        STARTED.store(0, Ordering::Release);
        // A mutex is acquired first. A zero-count semaphore starts blocked.
        // The first object is a mutex.
        if object == 1 {
            check(sdk::lock(object) == 0);
        }
        let tid = unsafe { sdk::thread_create(lock_worker, 0) };
        check(tid != sdk::ERROR);
        while STARTED.load(Ordering::Acquire) == 0 {
            sdk::yield_now();
        }
        sdk::sleep(2);
        check(sdk::unlock(object) == 0);
        check(sdk::thread_join(tid) == 0);
        check(sdk::close_sync(object) == 0);
    }
    STARTED.store(0, Ordering::Release);
    let tid = unsafe { sdk::thread_create(sleeper, 0) };
    check(tid != sdk::ERROR);
    while STARTED.load(Ordering::Acquire) == 0 {
        sdk::yield_now();
    }
    let mut woke = false;
    for _ in 0..1000 {
        if unsafe { sdk::syscall(28, tid, 0, 0, 0).0 } == 0 {
            woke = true;
            break;
        }
        sdk::yield_now();
    }
    check(woke && sdk::thread_join(tid) == 0);
    deadlock_test();
    memory_test();
    pipe_test();
    filesystem_test();
    network_test();
    security_test();
    pci_test();
    check(syscall_fuzz::run());
    let child = sdk::spawn_with(b"/AUNIVRA/ARGS.ELF", &["before", "exec"], &["MODE=start"]);
    check(child != sdk::ERROR && sdk::wait(child) == 37);
    let child = sdk::spawn(b"/AUNIVRA/PEER.ELF");
    check(child != sdk::ERROR);
    check(sdk::send(child, b"ping") == 0);
    let mut reply = [0u8; 64];
    let (length, sender) = sdk::receive(&mut reply);
    check(length == 4 && sender == child && &reply[..4] == b"pong");
    check(sdk::wait(child) == 42);
    let cache = sdk::block_cache_statistics().unwrap_or_else(|| {
        check(false);
        sdk::BlockCacheStatistics::default()
    });
    check(cache.capacity_sectors == 64 && cache.hits > 0 && cache.misses > 0);
    sdk::write(b"SCHED_TEST_PASS\n");
    sdk::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    sdk::write(b"SCHED_TEST_PANIC\n");
    sdk::exit(1)
}
