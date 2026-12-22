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
    let threads = unsafe {
        [
            sdk::thread_create(lock_cycle_worker, 0),
            sdk::thread_create(lock_cycle_worker, 1),
        ]
    };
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

fn check_named(condition: bool, name: &[u8]) {
    if !condition { sdk::write(name); }
    check(condition);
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

    const LARGE: usize = 1 << 21;
    let huge = sdk::map_large(true).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    check(huge as usize & (LARGE - 1) == 0);
    unsafe {
        check(huge.read_volatile() == 0);
        huge.write_volatile(17);
        huge.add(LARGE - 1).write_volatile(23);
    }
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        unsafe {
            huge.write_volatile(99);
        }
        sdk::exit(0);
    }
    check(sdk::wait(child) == 0);
    unsafe {
        check(huge.read_volatile() == 17);
        check(huge.add(LARGE - 1).read_volatile() == 23);
    }
    check(sdk::unmap(huge, LARGE));
    let huge = sdk::map_large(true).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    check(sdk::unmap(unsafe { huge.add(PAGE) }, PAGE));
    unsafe {
        huge.write_volatile(31);
        huge.add(2 * PAGE).write_volatile(32);
    }
    check(sdk::unmap(huge, PAGE));
    check(sdk::unmap(unsafe { huge.add(2 * PAGE) }, LARGE - 2 * PAGE));

    let protected = sdk::map(2 * PAGE, true).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    unsafe {
        protected.write_volatile(41);
    }
    check(sdk::protect(protected, PAGE, 0));
    check(sdk::protect(protected, PAGE, 1));
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        check(sdk::protect(protected, PAGE, 3));
        unsafe {
            protected.write_volatile(42);
        }
        sdk::exit(0);
    }
    check(sdk::wait(child) == 0);
    unsafe {
        check(protected.read_volatile() == 41);
    }
    check(sdk::protect(protected, 2 * PAGE, 3));
    check(sdk::unmap(protected, 2 * PAGE));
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

fn vectored_io_test() {
    let path = b"/tmp/vector-test";
    let fd = sdk::open(path, sdk::READ | sdk::WRITE | sdk::CREATE | sdk::EXCLUSIVE, 0o600);
    check(fd != sdk::ERROR);
    check(sdk::write_vectored(fd, &[b"ab", b"", b"cdef"]) == 6);
    let invalid = [b"x".as_ptr() as u64, 1, 0, 1];
    check(unsafe { sdk::syscall(96, fd, invalid.as_ptr() as u64, 2, 0).0 } == sdk::ERROR);
    check(sdk::seek(fd, 0));
    let (mut a, mut b) = ([0u8; 2], [0u8; 4]);
    check(sdk::read_vectored(fd, &mut [&mut a, &mut b]) == 6 && &a == b"ab" && &b == b"cdef");
    check(sdk::close(fd) && sdk::remove(path, false));

    let (read, write) = sdk::pipe().unwrap();
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        check(sdk::close(read));
        sdk::sleep(2);
        check(sdk::write_vectored(write, &[b"abc", b"def"]) == 6);
        check(sdk::close(write));
        sdk::exit(0);
    }
    check(sdk::close(write));
    let (mut first, mut rest) = ([0u8; 2], [0u8; 4]);
    check(sdk::read_vectored(read, &mut [&mut first, &mut rest]) == 2 && &first == b"ab");
    check(sdk::read_vectored(read, &mut [&mut rest]) == 4 && &rest == b"cdef");
    check(sdk::close(read) && sdk::wait(child) == 0);
}

fn protection_test() {
    const PAGE: usize = 4096;
    let p = sdk::map(3 * PAGE, true).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    unsafe {
        p.write_volatile(41);
        p.add(2 * PAGE).write_volatile(42);
    }
    check(sdk::protect(p, 2 * PAGE, sdk::PROT_READ));
    check(!sdk::protect(unsafe { p.add(1) }, PAGE, sdk::PROT_READ));
    check(!sdk::protect(p, PAGE, sdk::PROT_WRITE));
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        check(sdk::protect(p, PAGE, sdk::PROT_READ | sdk::PROT_WRITE));
        unsafe {
            p.write_volatile(99);
        }
        sdk::exit(0);
    }
    check(sdk::wait(child) == 0);
    unsafe {
        check(p.read_volatile() == 41);
    }
    check(sdk::protect(p, PAGE, sdk::PROT_NONE));
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        unsafe {
            core::hint::black_box(p.read_volatile());
        }
        sdk::exit(0);
    }
    let status = sdk::wait(child);
    check(status == sdk::ERROR); // Faulted processes report the ABI error status.
    check(sdk::protect(p, 3 * PAGE, sdk::PROT_READ | sdk::PROT_WRITE));
    unsafe {
        check(p.read_volatile() == 41 && p.add(2 * PAGE).read_volatile() == 42);
    }
    check(sdk::unmap(p, 3 * PAGE));
    let large = sdk::map_large(true).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    check(sdk::protect(
        unsafe { large.add(PAGE) },
        PAGE,
        sdk::PROT_READ,
    ));
    check(sdk::protect(
        large,
        1 << 21,
        sdk::PROT_READ | sdk::PROT_WRITE,
    ));
    check(sdk::unmap(large, 1 << 21));
}

fn poll_test() {
    let (read, write) = sdk::pipe().unwrap_or_else(|| { check(false); (0, 0) });
    let udp = sdk::udp_socket();
    check(udp != sdk::ERROR && sdk::bind_socket(udp, sdk::LOOPBACK, 7788));
    let mut fds = [sdk::PollFd::new(read, sdk::POLL_READ), sdk::PollFd::new(write, sdk::POLL_WRITE),
        sdk::PollFd::new(udp, sdk::POLL_READ | sdk::POLL_WRITE), sdk::PollFd::new(sdk::ERROR, sdk::POLL_READ)];
    check(sdk::poll(&mut fds) == 3);
    check(fds[0].revents == 0 && fds[1].revents == sdk::POLL_WRITE);
    check(fds[2].revents == sdk::POLL_WRITE && fds[3].revents == sdk::POLL_INVALID);
    check(sdk::write_fd(write, b"a") == 1);
    check(sdk::send_to(udp, b"b", sdk::Endpoint { address: sdk::LOOPBACK, port: 7788, reserved: 0 }) == 1);
    check(sdk::poll(&mut fds) == 4 && fds[0].revents == sdk::POLL_READ);
    check(fds[2].revents == sdk::POLL_READ | sdk::POLL_WRITE);
    let mut bytes = [0; 1];
    check(sdk::read_fd(read, &mut bytes) == 1 && bytes[0] == b'a');
    check(sdk::receive_from(udp, &mut bytes, &mut sdk::Endpoint::default()) == 1 && bytes[0] == b'b');
    check(sdk::close(write));
    check(sdk::poll(&mut fds[..1]) == 1 && fds[0].revents == sdk::POLL_READ | sdk::POLL_HANGUP);
    fds[0].events = 0x8000;
    check(sdk::poll(&mut fds) == sdk::ERROR);
    check(sdk::close(read) && sdk::close(udp));
}

fn file_mapping_test() {
    const PAGE: usize = 4096;
    let path = b"/tmp/model-mapping-test";
    let fd = sdk::open(path, sdk::READ | sdk::WRITE | sdk::CREATE | sdk::EXCLUSIVE, 0o600);
    check(fd != sdk::ERROR);
    for i in 0..8 {
        check(sdk::write_fd(fd, &[0x30 + i; 1024]) == 1024);
    }
    check(sdk::write_fd(fd, b"enddata") == 7);
    check(sdk::map_file(fd, 1, PAGE).is_none());
    check(sdk::map_file(fd, 0, 0).is_none());
    check(sdk::map_file(fd, 3 * PAGE, PAGE).is_none());
    let whole = sdk::map_file(fd, 0, 2 * PAGE + 7).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    let tail = sdk::map_file(fd, PAGE, PAGE + 7).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    check(sdk::seek(fd, PAGE as u64));
    check(sdk::write_fd(fd, b"changed") == 7);
    let write_only = sdk::open(path, sdk::WRITE, 0);
    check(write_only != sdk::ERROR && sdk::map_file(write_only, 0, PAGE).is_none());
    check(sdk::close(write_only) && sdk::close(fd) && sdk::remove(path, false));
    unsafe {
        check(whole.read_volatile() == 0x30);
        check(whole.add(PAGE).read_volatile() == 0x34);
        check(tail.read_volatile() == 0x34);
        check(tail.add(PAGE).read_volatile() == b'e');
        check(tail.add(PAGE + 7).read_volatile() == 0);
    }
    check(sdk::protect(whole, PAGE, sdk::PROT_READ | sdk::PROT_WRITE));
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        unsafe { whole.write_volatile(99) };
        sdk::exit(0);
    }
    check(sdk::wait(child) == 0);
    unsafe { check(whole.read_volatile() == 0x30) };
    check(sdk::unmap(whole, PAGE));
    unsafe { check(whole.add(PAGE).read_volatile() == 0x34) };
    check(sdk::unmap(unsafe { whole.add(PAGE) }, 2 * PAGE));
    check(sdk::unmap(tail, 2 * PAGE));

    // Exercise a model-sized private view without committing every user page.
    const MODEL_BYTES: usize = 32 << 20;
    let model_path = b"/tmp/model-weights-test";
    let model = sdk::open(model_path, sdk::READ | sdk::WRITE | sdk::CREATE | sdk::EXCLUSIVE, 0o600);
    check(model != sdk::ERROR && sdk::seek(model, (MODEL_BYTES - 1) as u64));
    check(sdk::write_fd(model, &[0x5a]) == 1);
    let weights = sdk::map_file(model, 0, MODEL_BYTES).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    let shared_weights = sdk::map_file_shared(model, 0, MODEL_BYTES).unwrap();
    let shared_tail = sdk::map_file_shared(model, MODEL_BYTES - PAGE, PAGE).unwrap();
    unsafe {
        check(shared_weights.read_volatile() == 0);
        check(shared_weights.add(MODEL_BYTES - 1).read_volatile() == 0x5a);
        check(shared_tail.add(PAGE - 1).read_volatile() == 0x5a);
    }
    check(sdk::unmap(shared_weights, MODEL_BYTES) && sdk::unmap(shared_tail, PAGE));
    check(sdk::close(model) && sdk::remove(model_path, false));
    unsafe {
        check(weights.read_volatile() == 0);
        check(weights.add(MODEL_BYTES - 1).read_volatile() == 0x5a);
    }
    check(sdk::unmap(weights, MODEL_BYTES));
}

fn shared_file_mapping_test() {
    const PAGE: usize = 4096;
    let path = b"/tmp/shared-weights-test";
    let fd = sdk::open(path, sdk::READ | sdk::WRITE | sdk::CREATE | sdk::EXCLUSIVE, 0o600);
    check(fd != sdk::ERROR);
    check(sdk::write_fd(fd, b"weights") == 7);
    let before = sdk::shared_file_statistics().unwrap();
    let first = sdk::map_file_shared(fd, 0, PAGE).unwrap();
    let second = sdk::map_file_shared(fd, 0, PAGE).unwrap();
    unsafe { check(first.read_volatile() == b'w') };
    let populated = sdk::shared_file_statistics().unwrap();
    unsafe { check(second.read_volatile() == b'w') };
    let reused = sdk::shared_file_statistics().unwrap();
    check(populated[0] == before[0] + 1 && reused[0] == populated[0] && reused[1] == populated[1] + 1);
    check(!sdk::protect(first, PAGE, sdk::PROT_READ | sdk::PROT_WRITE));
    check(sdk::seek(fd, 0) && sdk::write_fd(fd, b"new") == 3);
    let newer = sdk::map_file_shared(fd, 0, PAGE).unwrap();
    unsafe { check(newer.read_volatile() == b'n' && first.read_volatile() == b'w') };
    check(sdk::unmap(first, PAGE));
    unsafe { check(second.read_volatile() == b'w') };
    check(sdk::unmap(second, PAGE) && sdk::unmap(newer, PAGE));
    check(sdk::shared_file_statistics().unwrap()[0] == before[0]);
    check(sdk::close(fd) && sdk::remove(path, false));
}

fn filesystem_test() {
    let dir = b"/tmp/scheduler-test";
    let path = b"/tmp/scheduler-test/data";
    check(sdk::user_id() == 0);
    check_named(sdk::check_filesystem(), b"FS_INITIAL_CONSISTENCY_FAIL\n");
    let before = sdk::filesystem_capacity(b"/").unwrap_or_else(|| { check(false); [0; 4] });
    check_named(before[0] == 64 << 20 && before[2] == 1024, b"FS_CAPACITY_FAIL\n");
    check(sdk::filesystem_capacity(b"/missing-capacity").is_none());
    check(sdk::mkdir(dir, 0o755));
    let fd = sdk::open(
        path,
        sdk::READ | sdk::WRITE | sdk::CREATE | sdk::EXCLUSIVE,
        0o600,
    );
    check(fd != sdk::ERROR);
    let created = sdk::file_times(path).unwrap_or_else(|| {
        check(false);
        sdk::FileTimes::default()
    });
    check(sdk::unix_ns().is_some_and(|now| now >= created.created) && created.created != 0);
    sdk::sleep(2);
    check(sdk::write_fd(fd, b"abcdef") == 6);
    let allocated = sdk::filesystem_capacity(dir).unwrap_or_else(|| { check(false); [0; 4] });
    check_named(allocated[1] == before[1] + 6 && allocated[3] == before[3] + 2, b"FS_ALLOCATION_FAIL\n");
    check_named(sdk::check_filesystem(), b"FS_OPEN_CONSISTENCY_FAIL\n");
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
    let used = sdk::file_times(path).unwrap_or_else(|| {
        check(false);
        sdk::FileTimes::default()
    });
    check(
        used.created == created.created
            && used.modified > created.modified
            && used.accessed >= used.modified,
    );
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
    let group_path = b"/tmp/scheduler-group";
    let group_file = sdk::open(group_path, sdk::READ | sdk::WRITE | sdk::CREATE | sdk::EXCLUSIVE, 0o640);
    check(group_file != sdk::ERROR && sdk::close(group_file));
    check(sdk::set_file_group(group_path, 1234) && sdk::file_group(group_path) == Some(1234));
    let group_child = sdk::fork();
    check(group_child != sdk::ERROR);
    if group_child == 0 {
        check(sdk::set_group_id(1234) && sdk::set_user_id(1000));
        check(sdk::group_id() == 1234 && !sdk::set_group_id(0));
        let file = sdk::open(group_path, sdk::READ, 0);
        check(file != sdk::ERROR && sdk::close(file));
        check(sdk::open(group_path, sdk::WRITE, 0) == sdk::ERROR);
        check(sdk::security_event(0).is_err());
        sdk::exit(0);
    }
    check(sdk::wait(group_child) == 0 && sdk::remove(group_path, false));
    check(sdk::chmod(path, 0o644));
    let changed = sdk::file_times(path).unwrap_or_else(|| {
        check(false);
        sdk::FileTimes::default()
    });
    check(changed.changed >= used.changed && changed.modified == used.modified);
    let before_unlink = sdk::filesystem_capacity(dir).unwrap_or_else(|| { check(false); [0; 4] });
    check(sdk::remove(path, false));
    check_named(sdk::check_filesystem(), b"FS_UNLINK_CONSISTENCY_FAIL\n");
    let unlinked = sdk::filesystem_capacity(dir).unwrap_or_else(|| { check(false); [0; 4] });
    check_named(unlinked[1] == before_unlink[1] && unlinked[3] == before_unlink[3], b"FS_UNLINK_CAPACITY_FAIL\n");
    check(sdk::stat(path).is_none());
    check(sdk::file_times(path).is_none());
    check(sdk::seek(fd, 0));
    check(sdk::read_fd(fd, &mut bytes) == 6 && &bytes[..6] == b"abcdef");
    check(sdk::close(fd));
    check(sdk::remove(b"/tmp/visible", false));
    check(sdk::remove(b"/tmp/scheduler-test/private", true));
    check(sdk::remove(dir, true));
    check_named(sdk::check_filesystem() && sdk::filesystem_capacity(b"/") == Some(before), b"FS_FINAL_CHECK_FAIL\n");
}

fn executable_permissions_test() {
    let path = b"/tmp/exec-permissions";
    let fd = sdk::open(path, sdk::WRITE | sdk::CREATE | sdk::EXCLUSIVE, 0o644);
    check(fd != sdk::ERROR);
    // A static ELF whose sole instruction sequence exits with status 42.
    let code = b"\xb8\x00\x00\x00\x00\xbf\x2a\x00\x00\x00\xcd\x80";
    let mut header = [0u8; 120];
    header[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    header[16..18].copy_from_slice(&2u16.to_le_bytes());
    header[18..20].copy_from_slice(&62u16.to_le_bytes());
    header[20..24].copy_from_slice(&1u32.to_le_bytes());
    header[24..32].copy_from_slice(&0x401000u64.to_le_bytes());
    header[32..40].copy_from_slice(&64u64.to_le_bytes());
    header[52..54].copy_from_slice(&64u16.to_le_bytes());
    header[54..56].copy_from_slice(&56u16.to_le_bytes());
    header[56..58].copy_from_slice(&1u16.to_le_bytes());
    header[64..68].copy_from_slice(&1u32.to_le_bytes());
    header[68..72].copy_from_slice(&5u32.to_le_bytes());
    header[72..80].copy_from_slice(&4096u64.to_le_bytes());
    header[80..88].copy_from_slice(&0x401000u64.to_le_bytes());
    header[96..104].copy_from_slice(&(code.len() as u64).to_le_bytes());
    header[104..112].copy_from_slice(&(code.len() as u64).to_le_bytes());
    header[112..120].copy_from_slice(&4096u64.to_le_bytes());
    check(sdk::write_fd(fd, &header) == header.len() as u64);
    check(sdk::seek(fd, 4096) && sdk::write_fd(fd, code) == code.len() as u64);
    check(sdk::close(fd) && sdk::spawn(path) == sdk::ERROR);
    check(sdk::chmod(path, 0o700));
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        check(sdk::set_user_id(1000) && sdk::spawn(path) == sdk::ERROR);
        sdk::exit(0);
    }
    check(sdk::wait(child) == 0);
    check(sdk::chmod(path, 0o755));
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        check(sdk::set_user_id(1000));
        let program = sdk::spawn(path);
        check(program != sdk::ERROR && sdk::wait(program) == 42);
        sdk::exit(0);
    }
    check(sdk::wait(child) == 0 && sdk::remove(path, false));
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

fn trace_test() {
    let before = sdk::interrupt_statistics().unwrap();
    sdk::sleep(2);
    let after = sdk::interrupt_statistics().unwrap();
    check(after[0] > before[0]);
    check(!sdk::configure_trace(4));
    check(sdk::configure_trace(sdk::TRACE_SYSCALL | sdk::TRACE_DISPATCH));
    check(sdk::abi_version() == 1);
    sdk::yield_now();
    check(sdk::configure_trace(0));
    let mut sequence = 0;
    let mut syscall_seen = false;
    let mut dispatch_seen = false;
    while let Some(event) = sdk::trace_event(sequence).unwrap() {
        check(event.sequence >= sequence && event.pid == sdk::process_id());
        syscall_seen |= event.kind == sdk::TRACE_SYSCALL && event.value == 30;
        dispatch_seen |= event.kind == sdk::TRACE_DISPATCH;
        sequence = event.sequence + 1;
    }
    check(syscall_seen && dispatch_seen);
}

fn security_test() {
    let features = sdk::security_features();
    check(features & !127 == 0);
    check(features & sdk::FEATURE_WRITE_PROTECT != 0);
    let mut bytes = [0u8; 32];
    if features & sdk::FEATURE_RDRAND != 0 {
        check(sdk::random_bytes(&mut bytes));
        check(bytes.iter().any(|&b| b != 0));
    } else {
        check(!sdk::random_bytes(&mut bytes));
    }
    let mut oversized = [0u8; 257];
    check(!sdk::random_bytes(&mut oversized));
    check(sdk::security_event(0).is_ok_and(|event| event.is_some()));
    let child = sdk::fork();
    check(child != sdk::ERROR);
    if child == 0 {
        let original = sdk::capabilities();
        check(original & (sdk::CAP_IDENTITY | sdk::CAP_AUDIT) != 0);
        check(sdk::restrict_capabilities(0));
        check(!sdk::restrict_capabilities(original));
        check(!sdk::check_filesystem());
        check(sdk::security_event(0).is_err());
        check(!sdk::configure_trace(0) && sdk::trace_event(0).is_err());
        check(!sdk::set_user_id(1000));
        check(!sdk::restrict_syscalls(0, 0));
        check(sdk::restrict_syscalls(u64::MAX & !(1 << 30), u64::MAX));
        check(sdk::abi_version() == sdk::ERROR);
        check(!sdk::restrict_syscalls(u64::MAX, u64::MAX));
        let grandchild = sdk::fork();
        check(grandchild != sdk::ERROR);
        if grandchild == 0 {
            check(sdk::abi_version() == sdk::ERROR && sdk::capabilities() == 0);
            sdk::exit(0);
        }
        check(sdk::wait(grandchild) == 0);
        sdk::exit(0);
    }
    check(sdk::wait(child) == 0);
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

fn clock_test() {
    let resolution = sdk::clock_resolution_ns();
    check(resolution > 0 && resolution <= 10_000_000);
    let first = sdk::monotonic_ns();
    let mut previous = first;
    for _ in 0..100 {
        let current = sdk::monotonic_ns();
        check(current >= previous);
        previous = current;
    }
    sdk::sleep(3);
    check(sdk::monotonic_ns() > first);
}

extern "C" fn immediate(_: u64) -> ! {
    sdk::thread_exit(0)
}

fn resource_test() {
    use sdk::process_info as info;
    macro_rules! verify {
        ($condition:expr) => {
            if !$condition {
                sdk::write(concat!("RESOURCE_FAIL ", stringify!($condition), "\n").as_bytes());
                check(false);
            }
        };
    }
    let stats = info::statistics().unwrap_or_else(|| {
        check(false);
        Default::default()
    });
    verify!(stats.pid == sdk::process_id() && stats.virtual_bytes > 0 && stats.threads == 1);
    verify!(stats.cpu_ns > 0 && stats.dispatches > 0);
    verify!(stats.ready_wait_ns > 0 && stats.max_ready_wait_ns <= stats.ready_wait_ns);
    let memory = info::limit(info::VIRTUAL_BYTES).unwrap_or(0);
    let threads = info::limit(info::THREADS).unwrap_or(0);
    let children = info::limit(info::CHILDREN).unwrap_or(0);
    verify!(!info::set_limit(
        info::VIRTUAL_BYTES,
        stats.virtual_bytes - 1,
    ));
    verify!(info::set_limit(
        info::VIRTUAL_BYTES,
        stats.virtual_bytes + 4096,
    ));
    let page = sdk::map(4096, true).unwrap_or_else(|| {
        check(false);
        core::ptr::null_mut()
    });
    verify!(sdk::map(4096, true).is_none());
    verify!(sdk::map_large(true).is_none());
    verify!(sdk::unmap(page, 4096));
    verify!(info::set_limit(info::VIRTUAL_BYTES, memory));
    verify!(info::set_limit(info::THREADS, 1));
    verify!(unsafe { sdk::thread_create(immediate, 0) } == sdk::ERROR);
    verify!(info::set_limit(info::THREADS, threads));
    verify!(info::set_limit(info::CHILDREN, 0));
    verify!(sdk::fork() == sdk::ERROR);
    verify!(info::set_limit(info::CHILDREN, children));
    verify!(info::limit(99).is_none());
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
    protection_test();
    poll_test();
    pipe_test();
    vectored_io_test();
    filesystem_test();
    executable_permissions_test();
    file_mapping_test();
    shared_file_mapping_test();
    trace_test();
    network_test();
    security_test();
    pci_test();
    clock_test();
    resource_test();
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
