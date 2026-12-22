use aunivra_user_sdk as sdk;
use core::{
    arch::asm,
    ptr,
    sync::atomic::{AtomicU64, Ordering},
};

const PROCESSES: usize = 100;
const THREADS: usize = 1000;
static STARTED: AtomicU64 = AtomicU64::new(0);
static GATE: AtomicU64 = AtomicU64::new(0);
static mut PROCESS_IDS: [u64; PROCESSES] = [0; PROCESSES];
static mut THREAD_IDS: [u64; THREADS] = [0; THREADS];

fn check(ok: bool, stage: &[u8]) {
    if !ok {
        sdk::write(stage);
        sdk::exit(1);
    }
}

extern "C" fn worker(_: u64) -> ! {
    STARTED.fetch_add(1, Ordering::Release);
    let gate = GATE.load(Ordering::Acquire);
    let result = sdk::lock(gate);
    if result == 0 {
        sdk::unlock(gate);
    }
    sdk::thread_exit(result)
}

pub fn cycle() {
    STARTED.store(0, Ordering::Release);
    check(sdk::abi_version() == sdk::ABI_VERSION, b"STRESS_FAIL_ABI\n");
    let baseline = sdk::statistics().unwrap();
    let memory = sdk::map(8192, true).unwrap();
    unsafe {
        memory.cast::<u64>().write_volatile(0x1234_5678);
        memory.add(4096).cast::<u64>().write_volatile(0xabcd);
    }
    // Only the initial thread accesses the ID arrays.
    let processes = unsafe { &mut *ptr::addr_of_mut!(PROCESS_IDS) };
    for pid in processes.iter_mut() {
        *pid = sdk::spawn(b"/AUNIVRA/PEER.ELF");
        check(*pid != sdk::ERROR, b"STRESS_FAIL_SPAWN\n");
    }
    let gate = sdk::semaphore(0);
    check(gate != sdk::ERROR, b"STRESS_FAIL_SEMAPHORE\n");
    GATE.store(gate, Ordering::Release);
    let threads = unsafe { &mut *ptr::addr_of_mut!(THREAD_IDS) };
    for tid in threads.iter_mut() {
        *tid = unsafe { sdk::thread_create(worker, 0) };
        check(*tid != sdk::ERROR, b"STRESS_FAIL_THREAD\n");
    }
    while STARTED.load(Ordering::Acquire) != THREADS as u64 {
        sdk::yield_now();
    }
    let peak = sdk::statistics().unwrap();
    check(
        peak.processes >= (PROCESSES + 1) as u64
            && peak.threads >= (THREADS + PROCESSES + 1) as u64,
        b"STRESS_FAIL_CONCURRENCY\n",
    );
    for &pid in processes.iter() {
        check(sdk::send(pid, b"ping") == 0, b"STRESS_FAIL_SEND\n");
        let mut reply = [0u8; 64];
        let (length, sender) = sdk::receive(&mut reply);
        check(
            length == 4 && sender == pid && &reply[..4] == b"pong",
            b"STRESS_FAIL_REPLY\n",
        );
        check(sdk::wait(pid) == 42, b"STRESS_FAIL_WAIT\n");
        check(
            unsafe { memory.cast::<u64>().read_volatile() } == 0x1234_5678,
            b"STRESS_FAIL_ISOLATION\n",
        );
    }
    check(sdk::unlock(gate) == 0, b"STRESS_FAIL_WAKE\n");
    for &tid in threads.iter() {
        check(sdk::thread_join(tid) == 0, b"STRESS_FAIL_JOIN\n");
    }
    check(sdk::close_sync(gate) == 0, b"STRESS_FAIL_CLOSE\n");
    check(sdk::unmap(memory, 8192), b"STRESS_FAIL_UNMAP\n");
    let fault = sdk::spawn(b"/AUNIVRA/FALL.ELF");
    check(
        fault != sdk::ERROR && sdk::wait(fault) == sdk::ERROR,
        b"STRESS_FAIL_KERNEL_ISOLATION\n",
    );
    let pressure_before = sdk::memory_pressure_statistics().unwrap();
    let pressure = sdk::spawn(b"/AUNIVRA/PRESS.ELF");
    check(
        pressure != sdk::ERROR && sdk::wait(pressure) == sdk::ERROR,
        b"STRESS_FAIL_PRESSURE\n",
    );
    let pressure_after = sdk::memory_pressure_statistics().unwrap();
    check(
        pressure_after.reserve_bytes > 0
            && pressure_after.denied_user_pages > pressure_before.denied_user_pages
            && pressure_after.free_bytes > pressure_before.reserve_bytes,
        b"STRESS_FAIL_PRESSURE_RESERVE\n",
    );
    let after = sdk::statistics().unwrap();
    check(
        after.processes == 1 && after.threads == 1,
        b"STRESS_FAIL_RECLAIM\n",
    );
    check(
        after.process_owned_bytes == baseline.process_owned_bytes,
        b"STRESS_FAIL_PAGE_LEAK\n",
    );
}

pub fn tsc() -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe {
        asm!("lfence", "rdtsc", out("eax") lo, out("edx") hi, options(nostack));
    }
    u64::from(hi) << 32 | u64::from(lo)
}

static PING: AtomicU64 = AtomicU64::new(0);
extern "C" fn ping_worker(_: u64) -> ! {
    for _ in 0..1000 {
        while PING.load(Ordering::Acquire) != 1 {
            sdk::yield_now();
        }
        PING.store(0, Ordering::Release);
        sdk::yield_now();
    }
    sdk::thread_exit(0)
}

pub fn benchmark() {
    PING.store(0, Ordering::Release);
    let worker = unsafe { sdk::thread_create(ping_worker, 0) };
    check(worker != sdk::ERROR, b"STRESS_FAIL_BENCHMARK\n");
    let before = sdk::statistics().unwrap().switches;
    let start = tsc();
    for _ in 0..1000 {
        PING.store(1, Ordering::Release);
        while PING.load(Ordering::Acquire) != 0 {
            sdk::yield_now();
        }
    }
    check(
        sdk::thread_join(worker) == 0,
        b"STRESS_FAIL_BENCHMARK_JOIN\n",
    );
    let elapsed = tsc().wrapping_sub(start);
    let switches = sdk::statistics()
        .unwrap()
        .switches
        .wrapping_sub(before)
        .max(1);
    let switch_cycles = elapsed / switches;
    let start = tsc();
    for _ in 0..1000 {
        core::hint::black_box(sdk::abi_version());
    }
    let syscall_cycles = tsc().wrapping_sub(start) / 1000;
    // Expose raw TSC measurements to the host through a fixed marker.
    let mut line = *b"STRESS_METRICS switch=0000000000000000 syscall=0000000000000000\n";
    hex(&mut line[22..38], switch_cycles);
    hex(&mut line[47..63], syscall_cycles);
    sdk::write(&line);
}

fn hex(out: &mut [u8], mut value: u64) {
    for b in out.iter_mut().rev() {
        *b = b"0123456789abcdef"[(value & 15) as usize];
        value >>= 4;
    }
}
