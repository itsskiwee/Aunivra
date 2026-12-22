//! Single-CPU preemptive process and thread scheduler.
use crate::{
    descriptors::{self, Descriptor, MAX_DESCRIPTORS, Pipe},
    heap::KernelStack,
    process_context::{self as context, ExtendedState, Frame},
    process_vm::AddressSpace,
    serial_hex, serial_line, serial_write,
};
use alloc::{
    alloc::{Layout, alloc},
    boxed::Box,
    vec::Vec,
};
use core::{
    arch::asm,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

const DEFAULT_SLICE: u64 = 4;
const AGING_TICKS: u64 = 16;
const ERROR: u64 = u64::MAX;
const MESSAGE_BYTES: usize = 64;
const MESSAGE_LIMIT: usize = 32;
// Hard ceilings also apply to root. Per-process limits may be lowered below them.
const MAX_PROCESSES: usize = 256;
const MAX_THREADS: usize = 2048;
const HARD_LIMITS: [u64; 3] = [1 << 30, 1024, 128];
const CAP_IDENTITY: u64 = 1;
const CAP_NETWORK: u64 = 2;
const CAP_AUDIT: u64 = 4;
const CAP_RESOURCES: u64 = 8;
const ROOT_CAPS: u64 = CAP_IDENTITY | CAP_NETWORK | CAP_AUDIT | CAP_RESOURCES;
static NEXT_PID: AtomicU64 = AtomicU64::new(1);
static NEXT_TID: AtomicU64 = AtomicU64::new(1);
static RUNNING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

fn id(source: &AtomicU64) -> Option<u64> {
    source
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
        .ok()
}

fn denied(pid: u64, syscall: u64) -> u64 {
    crate::security_audit::record(crate::security_audit::Event::PermissionDenied, pid, syscall);
    ERROR
}

fn try_box<T>(value: T) -> Result<Box<T>, T> {
    let p = unsafe { alloc(Layout::new::<T>()) }.cast::<T>();
    if p.is_null() {
        return Err(value);
    }
    unsafe {
        p.write(value);
        Ok(Box::from_raw(p))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Ready,
    Running,
    Sleeping(u64),
    WaitProcess(u64),
    WaitThread(u64),
    WaitSync(u64),
    WaitMessage {
        address: u64,
        capacity: usize,
    },
    WaitIo {
        descriptor: usize,
        address: u64,
        length: usize,
        write: bool,
    },
}

#[derive(Clone, Copy)]
struct Message {
    sender: u64,
    length: usize,
    bytes: [u8; MESSAGE_BYTES],
}

struct Process {
    id: u64,
    parent: u64,
    uid: u64,
    gid: u64,
    capabilities: u64,
    syscall_filter: [u64; 2],
    space: Option<AddressSpace>,
    status: Option<u64>,
    completed: Vec<(u64, u64)>,
    locks: Vec<SyncObject>,
    messages: Vec<Message>,
    priority: u8,
    next_stack: usize,
    free_stacks: Vec<usize>,
    descriptors: [Option<Descriptor>; MAX_DESCRIPTORS],
    limits: [u64; 3], // virtual bytes, live threads, unreaped children
    cpu_ns: u64,
    dispatches: u64,
    ready_wait_ns: u64,
    max_ready_wait_ns: u64,
}

enum SyncKind {
    Mutex { owner: Option<u64> },
    Semaphore { count: u64 },
}

struct SyncObject {
    id: u64,
    kind: SyncKind,
}
static NEXT_SYNC: AtomicU64 = AtomicU64::new(1);
static NEXT_PIPE: AtomicU64 = AtomicU64::new(1);

struct Thread {
    id: u64,
    process: u64,
    stack_slot: usize,
    kernel_stack: KernelStack,
    frame: Frame,
    extended: ExtendedState,
    state: State,
    priority: u8,
    ready_since: u64,
    ready_since_ns: u64,
    slice: u64,
    remaining: u64,
    wait_order: u64,
}

struct Scheduler {
    kernel_root: u64,
    root: u64,
    processes: Vec<Box<Process>>,
    threads: Vec<Box<Thread>>,
    cursor: usize,
    switches: u64,
    syscalls: u64,
    syscall_cycles: u64,
    switch_cycles: u64,
    switch_samples: u64,
    sequence: u64,
    pipes: Vec<Box<Pipe>>,
}

fn clock() -> u64 {
    crate::timer::ticks()
}
fn cycles() -> u64 {
    let low: u32;
    let high: u32;
    unsafe { asm!("lfence", "rdtsc", out("eax") low, out("edx") high, options(nostack)) };
    u64::from(high) << 32 | u64::from(low)
}

impl Scheduler {
    fn new(kernel_root: u64) -> Self {
        Self {
            kernel_root,
            root: 0,
            processes: Vec::new(),
            threads: Vec::new(),
            cursor: 0,
            switches: 0,
            syscalls: 0,
            syscall_cycles: 0,
            switch_cycles: 0,
            switch_samples: 0,
            sequence: 0,
            pipes: Vec::new(),
        }
    }

    fn process(&self, id: u64) -> Option<usize> {
        self.processes.iter().position(|p| p.id == id)
    }
    fn thread(&self, id: u64) -> Option<usize> {
        self.threads.iter().position(|t| t.id == id)
    }

    fn resource_usage(&self, pid: u64) -> Option<[u64; 3]> {
        let p = self.process(pid)?;
        Some([
            self.processes[p].space.as_ref()?.reserved_bytes() as u64,
            self.threads.iter().filter(|t| t.process == pid).count() as u64,
            self.processes.iter().filter(|child| child.parent == pid).count() as u64,
        ])
    }

    fn can_create_child(&self, pid: u64) -> bool {
        let Some(p) = self.process(pid) else { return false; };
        self.resource_usage(pid).is_some_and(|u| u[2] < self.processes[p].limits[2])
    }

    /// Query or change a process's limits. Non-root processes may only lower
    /// their limits, and no process may set a limit below current usage.
    fn resource_limit(&mut self, pid: u64, kind: u64, value: u64, operation: u64) -> u64 {
        let Some(p) = self.process(pid) else { return ERROR; };
        let Ok(kind) = usize::try_from(kind) else { return ERROR; };
        if kind >= 3 { return ERROR; }
        match operation {
            0 => self.processes[p].limits[kind],
            1 if value <= HARD_LIMITS[kind]
                && (self.processes[p].capabilities & CAP_RESOURCES != 0 || value <= self.processes[p].limits[kind])
                && self.resource_usage(pid).is_some_and(|u| value >= u[kind]) => {
                self.processes[p].limits[kind] = value;
                0
            }
            _ => ERROR,
        }
    }

    fn process_statistics(&self, pid: u64) -> Option<[u64; 9]> {
        let p = self.process(pid)?;
        let process = &self.processes[p];
        let usage = self.resource_usage(pid)?;
        Some([pid, usage[0], process.space.as_ref()?.owned_bytes() as u64,
            process.cpu_ns, process.dispatches, process.ready_wait_ns,
            process.max_ready_wait_ns, usage[1], usage[2]])
    }
    fn ready(&mut self, index: usize) {
        self.threads[index].state = State::Ready;
        self.threads[index].ready_since = clock();
        self.threads[index].ready_since_ns = crate::timer::monotonic_ns();
    }
    fn result(&mut self, tid: u64, result: u64) {
        if let Some(i) = self.thread(tid) {
            self.threads[i].frame.rax = result;
        }
    }

    fn spawn(&mut self, image: &[u8], parent: u64, arguments: &[u8]) -> Result<u64, ()> {
        if self.processes.len() >= MAX_PROCESSES || self.threads.len() >= MAX_THREADS { return Err(()); }
        if parent != 0 && !self.can_create_child(parent) { return Err(()); }
        self.processes.try_reserve(1).map_err(|_| ())?;
        self.threads.try_reserve(1).map_err(|_| ())?;
        let pid = id(&NEXT_PID).ok_or(())?;
        let tid = id(&NEXT_TID).ok_or(())?;
        let (mut space, entry) = AddressSpace::load(image, self.kernel_root)?;
        let top = space.stack(0)?;
        let frame = crate::startup::frame(&mut space, entry, top, arguments)?;
        let kernel_stack = KernelStack::new().ok_or(())?;
        let priority = self
            .process(parent)
            .map_or(3, |p| self.processes[p].priority);
        let descriptors = self
            .process(parent)
            .map_or_else(descriptors::standard, |p| self.processes[p].descriptors);
        let uid = self.process(parent).map_or(0, |p| self.processes[p].uid);
        let gid = self.process(parent).map_or(0, |p| self.processes[p].gid);
        let limits = self.process(parent).map_or(HARD_LIMITS, |p| self.processes[p].limits);
        let capabilities = self.process(parent).map_or(ROOT_CAPS, |p| self.processes[p].capabilities);
        let syscall_filter = self.process(parent).map_or([u64::MAX; 2], |p| self.processes[p].syscall_filter);
        if space.reserved_bytes() as u64 > limits[0] || limits[1] == 0 { return Err(()); }
        let process = try_box(Process {
            id: pid,
            parent,
            uid,
            gid,
            capabilities,
            syscall_filter,
            space: Some(space),
            status: None,
            completed: Vec::new(),
            locks: Vec::new(),
            messages: Vec::new(),
            priority,
            next_stack: 1,
            free_stacks: Vec::new(),
            descriptors,
            limits,
            cpu_ns: 0,
            dispatches: 0,
            ready_wait_ns: 0,
            max_ready_wait_ns: 0,
        })
        .map_err(|_| ())?;
        let thread = try_box(Thread {
            id: tid,
            process: pid,
            stack_slot: 0,
            kernel_stack,
            frame,
            extended: ExtendedState::initial(),
            state: State::Ready,
            priority,
            ready_since: clock(),
            ready_since_ns: crate::timer::monotonic_ns(),
            slice: DEFAULT_SLICE,
            remaining: DEFAULT_SLICE,
            wait_order: 0,
        })
        .map_err(|_| ())?;
        self.processes.push(process);
        self.threads.push(thread);
        if parent != 0 {
            serial_line("AUNIVRA: USER_PROCESS_ENTER");
        }
        Ok(pid)
    }

    fn create_thread(
        &mut self,
        pid: u64,
        entry: usize,
        argument: usize,
        priority: u8,
    ) -> Result<u64, ()> {
        if self.threads.len() >= MAX_THREADS { return Err(()); }
        let p = self.process(pid).ok_or(())?;
        let slot = self.processes[p]
            .free_stacks
            .last()
            .copied()
            .unwrap_or(self.processes[p].next_stack);
        self.threads.try_reserve(1).map_err(|_| ())?;
        let live = self.threads.iter().filter(|t| t.process == pid).count();
        if live as u64 >= self.processes[p].limits[1]
            || !self.processes[p].space.as_ref().is_some_and(|s|
                s.reserved_bytes().checked_add(crate::process_vm::STACK_BYTES)
                    .is_some_and(|n| n as u64 <= self.processes[p].limits[0]))
        { return Err(()); }
        self.processes[p]
            .completed
            .try_reserve(live + 1)
            .map_err(|_| ())?;
        self.processes[p]
            .free_stacks
            .try_reserve(live + 1)
            .map_err(|_| ())?;
        let tid = id(&NEXT_TID).ok_or(())?;
        let kernel_stack = KernelStack::new().ok_or(())?;
        let space = self.processes[p].space.as_mut().ok_or(())?;
        if !space.executable(entry) {
            return Err(());
        }
        let top = space.stack(slot)?;
        if space.write(top - 8, &0u64.to_le_bytes()).is_err() {
            space.free_stack(slot);
            return Err(());
        }
        let thread = Thread {
            id: tid,
            process: pid,
            stack_slot: slot,
            kernel_stack,
            frame: Frame::user(entry, top - 8, argument),
            extended: ExtendedState::initial(),
            state: State::Ready,
            priority,
            ready_since: clock(),
            ready_since_ns: crate::timer::monotonic_ns(),
            slice: DEFAULT_SLICE,
            remaining: DEFAULT_SLICE,
            wait_order: 0,
        };
        match try_box(thread) {
            Ok(thread) => {
                if self.processes[p].free_stacks.last() == Some(&slot) {
                    self.processes[p].free_stacks.pop();
                } else {
                    self.processes[p].next_stack = slot.checked_add(1).ok_or(())?;
                }
                self.threads.push(thread);
                Ok(tid)
            }
            Err(_) => {
                self.processes[p].space.as_mut().unwrap().free_stack(slot);
                Err(())
            }
        }
    }

    /// Fork a single-threaded process, preserving the calling register state.
    fn fork(&mut self, pid: u64, tid: u64, mut frame: Frame) -> Result<u64, ()> {
        if self.processes.len() >= MAX_PROCESSES || self.threads.len() >= MAX_THREADS
            || self.threads.iter().filter(|t| t.process == pid).count() != 1 || !self.can_create_child(pid) {
            return Err(());
        }
        let p = self.process(pid).ok_or(())?;
        let t = self.thread(tid).ok_or(())?;
        self.processes.try_reserve(1).map_err(|_| ())?;
        self.threads.try_reserve(1).map_err(|_| ())?;
        let child_pid = id(&NEXT_PID).ok_or(())?;
        let child_tid = id(&NEXT_TID).ok_or(())?;
        let kernel_stack = KernelStack::new().ok_or(())?;
        let mut free_stacks = Vec::new();
        free_stacks
            .try_reserve(self.processes[p].free_stacks.len())
            .map_err(|_| ())?;
        free_stacks.extend_from_slice(&self.processes[p].free_stacks);
        let next_stack = self.processes[p].next_stack;
        let descriptors = self.processes[p].descriptors;
        let uid = self.processes[p].uid;
        let gid = self.processes[p].gid;
        let capabilities = self.processes[p].capabilities;
        let syscall_filter = self.processes[p].syscall_filter;
        let limits = self.processes[p].limits;
        // The caller's extended state is currently live in the CPU.
        context::save_extended(&mut self.threads[t].extended);
        let space = self.space_mut(pid).ok_or(())?.fork()?;
        let priority = self.processes[p].priority;
        let process = try_box(Process {
            id: child_pid,
            parent: pid,
            uid,
            gid,
            capabilities,
            syscall_filter,
            space: Some(space),
            status: None,
            completed: Vec::new(),
            locks: Vec::new(),
            messages: Vec::new(),
            priority,
            next_stack,
            free_stacks,
            descriptors,
            limits,
            cpu_ns: 0,
            dispatches: 0,
            ready_wait_ns: 0,
            max_ready_wait_ns: 0,
        })
        .map_err(|_| ())?;
        frame.rax = 0;
        let thread = try_box(Thread {
            id: child_tid,
            process: child_pid,
            stack_slot: self.threads[t].stack_slot,
            kernel_stack,
            frame,
            extended: self.threads[t].extended,
            state: State::Ready,
            priority: self.threads[t].priority,
            ready_since: clock(),
            ready_since_ns: crate::timer::monotonic_ns(),
            slice: self.threads[t].slice,
            remaining: self.threads[t].slice,
            wait_order: 0,
        })
        .map_err(|_| ())?;
        self.processes.push(process);
        self.threads.push(thread);
        Ok(child_pid)
    }

    fn wake(&mut self) {
        let now = clock();
        for thread in &mut self.threads {
            if matches!(thread.state, State::Sleeping(until) if now.wrapping_sub(until) as i64 >= 0)
            {
                thread.state = State::Ready;
                thread.ready_since = now;
                thread.ready_since_ns = crate::timer::monotonic_ns();
            }
        }
    }

    fn choose(&mut self) -> Option<u64> {
        self.wake();
        self.wake_io();
        let n = self.threads.len();
        if n == 0 {
            return None;
        }
        let now = clock();
        let mut best: Option<(usize, u64)> = None;
        for offset in 0..n {
            let i = (self.cursor + offset) % n;
            let t = &self.threads[i];
            if t.state != State::Ready {
                continue;
            }
            let score =
                u64::from(t.priority).saturating_add(now.wrapping_sub(t.ready_since) / AGING_TICKS);
            if best.is_none_or(|(_, old)| score > old) {
                best = Some((i, score));
            }
        }
        let (i, _) = best?;
        self.cursor = (i + 1) % n;
        self.threads[i].state = State::Running;
        self.threads[i].remaining = self.threads[i].slice;
        let wait = crate::timer::monotonic_ns().saturating_sub(self.threads[i].ready_since_ns);
        if let Some(p) = self.process(self.threads[i].process) {
            let process = &mut self.processes[p];
            process.dispatches = process.dispatches.saturating_add(1);
            process.ready_wait_ns = process.ready_wait_ns.saturating_add(wait);
            process.max_ready_wait_ns = process.max_ready_wait_ns.max(wait);
        }
        crate::trace::record(crate::trace::DISPATCH, self.threads[i].process, self.threads[i].id);
        Some(self.threads[i].id)
    }

    fn remove_thread(&mut self, tid: u64) -> Option<(u64, usize)> {
        let i = self.thread(tid)?;
        let thread = self.threads.swap_remove(i);
        if self.cursor > i {
            self.cursor -= 1;
        }
        if self.cursor >= self.threads.len() {
            self.cursor = 0;
        }
        Some((thread.process, thread.stack_slot))
    }

    fn end_thread(&mut self, tid: u64, status: u64) {
        if let Some(i) = self.thread(tid) {
            let pid = self.threads[i].process;
            if let Some(p) = self.process(pid) {
                // A dying owner releases its mutexes and wakes their first waiters.
                for j in 0..self.processes[p].locks.len() {
                    let lock = self.processes[p].locks[j].id;
                    if matches!(self.processes[p].locks[j].kind, SyncKind::Mutex { owner: Some(o) } if o == tid)
                    {
                        self.release_lock(pid, lock, tid);
                    }
                }
            }
        }
        let Some((pid, slot)) = self.remove_thread(tid) else {
            return;
        };
        let Some(p) = self.process(pid) else {
            return;
        };
        if let Some(space) = self.processes[p].space.as_mut() {
            space.free_stack(slot);
        }
        if !self.threads.iter().any(|t| t.process == pid) {
            self.end_process(pid, status);
            return;
        }
        self.processes[p].free_stacks.push(slot);
        let waiter = self
            .threads
            .iter()
            .position(|t| t.process == pid && t.state == State::WaitThread(tid));
        if let Some(i) = waiter {
            self.threads[i].frame.rax = status;
            self.ready(i);
        } else {
            self.processes[p].completed.push((tid, status));
        }
    }

    fn end_process(&mut self, pid: u64, status: u64) {
        let Some(p) = self.process(pid) else {
            return;
        };
        while let Some(tid) = self.threads.iter().find(|t| t.process == pid).map(|t| t.id) {
            self.remove_thread(tid);
        }
        self.processes[p].space = None;
        self.processes[p].status = Some(status);
        self.processes[p].descriptors.fill(None);
        crate::net::cancel_pings(pid);
        self.prune_pipes();
        self.prune_files();
        if pid != self.root {
            serial_line("AUNIVRA: USER_MEMORY_RECLAIMED");
        }
        // Orphaned children are adopted by the session root.
        for child in &mut self.processes {
            if child.parent == pid {
                child.parent = self.root;
            }
        }
        let waiter = self.threads.iter().position(|t| {
            t.process == self.processes[p].parent && t.state == State::WaitProcess(pid)
        });
        if let Some(i) = waiter {
            self.threads[i].frame.rax = status;
            self.ready(i);
            self.processes.swap_remove(p);
        }
    }

    fn space(&self, pid: u64) -> Option<&AddressSpace> {
        self.processes.get(self.process(pid)?)?.space.as_ref()
    }

    fn space_mut(&mut self, pid: u64) -> Option<&mut AddressSpace> {
        let p = self.process(pid)?;
        self.processes[p].space.as_mut()
    }

    fn read(&mut self, pid: u64, address: u64, output: &mut [u8]) -> Result<(), ()> {
        let result = self.space_mut(pid)
            .ok_or(())?
            .read(address as usize, output);
        if result.is_err() {
            crate::security_audit::record(crate::security_audit::Event::InvalidUserBuffer, pid, 0);
        }
        result
    }

    fn write(&mut self, pid: u64, address: u64, bytes: &[u8]) -> Result<(), ()> {
        let result = self.space_mut(pid)
            .ok_or(())?
            .write(address as usize, bytes);
        if result.is_err() {
            crate::security_audit::record(crate::security_audit::Event::InvalidUserBuffer, pid, 1);
        }
        result
    }

    fn load_process_image(&self, pid: u64, path: &[u8]) -> Result<Vec<u8>, ()> {
        if path.get(..9).is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"/AUNIVRA/")) {
            return crate::boot_files::load_program(path).map_err(|_| ());
        }
        // Verified boot permits only the signed kernel's boot-volume allowlist.
        if cfg!(feature = "verified-boot") { return Err(()); }
        let p = self.process(pid).ok_or(())?;
        let credentials = crate::vfs::Credentials {
            uid: self.processes[p].uid, gid: self.processes[p].gid,
        };
        let image = crate::vfs::lock().executable(path, credentials).ok_or(())?;
        let mut copy = Vec::new();
        copy.try_reserve_exact(image.len()).map_err(|_| ())?;
        copy.extend_from_slice(&image);
        Ok(copy)
    }

    fn load_path(&mut self, pid: u64, address: u64, length: u64) -> Result<u64, ()> {
        if length == 0 || length >= 128 {
            return Err(());
        }
        let mut path = [0u8; 128];
        self.read(pid, address, &mut path[..length as usize])?;
        let image = self.load_process_image(pid, &path[..length as usize])?;
        self.spawn(&image, pid, crate::startup::EMPTY)
    }

    fn start_program(&mut self, pid: u64, tid: u64, f: Frame, replace: bool) -> u64 {
        let path_length = f.rsi as usize;
        let argument_length = f.r10 as usize;
        if path_length == 0 || path_length >= 128 || argument_length > crate::startup::MAX_BYTES {
            return ERROR;
        }
        if replace && self.threads.iter().filter(|t| t.process == pid).count() != 1 {
            return ERROR;
        }
        let mut path = [0u8; 128];
        let mut arguments = [0u8; crate::startup::MAX_BYTES];
        if self.read(pid, f.rdi, &mut path[..path_length]).is_err()
            || self
                .read(pid, f.rdx, &mut arguments[..argument_length])
                .is_err()
        {
            return ERROR;
        }
        let Ok(image) = self.load_process_image(pid, &path[..path_length]) else {
            return ERROR;
        };
        if !replace {
            return self
                .spawn(&image, pid, &arguments[..argument_length])
                .unwrap_or(ERROR);
        }
        let Some(p) = self.process(pid) else {
            return ERROR;
        };
        let Some(t) = self.thread(tid) else {
            return ERROR;
        };
        let Ok((mut space, entry)) = AddressSpace::load(&image, self.kernel_root) else {
            return ERROR;
        };
        let Ok(top) = space.stack(0) else {
            return ERROR;
        };
        let Ok(frame) =
            crate::startup::frame(&mut space, entry, top, &arguments[..argument_length])
        else {
            return ERROR;
        };
        if space.reserved_bytes() as u64 > self.processes[p].limits[0] { return ERROR; }
        self.processes[p].space = Some(space);
        self.processes[p].completed.clear();
        self.processes[p].locks.clear();
        self.processes[p].messages.clear();
        self.processes[p].next_stack = 1;
        self.processes[p].free_stacks.clear();
        self.threads[t].stack_slot = 0;
        self.threads[t].frame = frame;
        self.threads[t].extended = ExtendedState::initial();
        // The caller's state is still live on the CPU until a switch occurs.
        context::restore_extended(&self.threads[t].extended);
        0
    }

    fn file_call(&mut self, pid: u64, f: &Frame) -> u64 {
        let length = f.rsi as usize;
        if length == 0 || length >= 128 {
            return ERROR;
        }
        let mut path = [0u8; 128];
        if self.read(pid, f.rdi, &mut path[..length]).is_err() {
            return ERROR;
        }
        let path = &path[..length];
        let Ok(volume) = crate::boot_files::Volume::open() else {
            return ERROR;
        };
        if f.rax == 5 {
            return volume
                .is_directory(path)
                .map_or(ERROR, |dir| u64::from(!dir));
        }
        // The original boot filesystem ABI passes its fourth argument in RCX.
        let size = f.rcx as usize;
        if size == 0
            || size > 2048
            || !self
                .space(pid)
                .is_some_and(|s| s.valid(f.rdx as usize, size, true))
        {
            return ERROR;
        }
        let mut output = [0u8; 2048];
        let result = if f.rax == 3 {
            volume.list(path, &mut output[..size])
        } else {
            volume.read_file(path, &mut output[..size])
        };
        match result {
            Ok(n) if self.write(pid, f.rdx, &output[..n]).is_ok() => n as u64,
            _ => ERROR,
        }
    }

    fn input_call(&mut self, pid: u64, address: u64) -> u64 {
        use aunivra_boot_protocol::*;
        if !self
            .space(pid)
            .is_some_and(|s| s.valid(address as usize, size_of::<InputEvent>(), true))
        {
            return ERROR;
        }
        let event = match crate::input::poll_event() {
            Ok(None) => return 1,
            Err(crate::input::Error::NoDevice) => return 2,
            Err(_) => return 3,
            Ok(Some(event)) => event,
        };
        let record = match event {
            crate::input::Event::Key(key) => InputEvent {
                kind: INPUT_EVENT_KEY,
                flags: (if key.pressed { INPUT_KEY_PRESSED } else { 0 })
                    | (if key.extended { INPUT_KEY_EXTENDED } else { 0 })
                    | (if key.shift { INPUT_KEY_SHIFT } else { 0 })
                    | (if key.control { INPUT_KEY_CONTROL } else { 0 })
                    | (if key.alt { INPUT_KEY_ALT } else { 0 }),
                code: u32::from(key.scan_code),
                character: u32::from(key.character.unwrap_or(0)),
                ..InputEvent::default()
            },
            crate::input::Event::Pointer(pointer) => InputEvent {
                kind: INPUT_EVENT_POINTER,
                dx: i32::from(pointer.dx),
                dy: i32::from(pointer.dy),
                buttons: u32::from(pointer.buttons),
                ..InputEvent::default()
            },
        };
        let bytes = unsafe {
            core::slice::from_raw_parts(
                (&record as *const InputEvent).cast::<u8>(),
                size_of::<InputEvent>(),
            )
        };
        if self.write(pid, address, bytes).is_ok() {
            0
        } else {
            ERROR
        }
    }

    fn create_sync(&mut self, pid: u64, kind: u64, count: u64) -> u64 {
        let Some(p) = self.process(pid) else {
            return ERROR;
        };
        let kind = match kind {
            0 => SyncKind::Mutex { owner: None },
            1 => SyncKind::Semaphore { count },
            _ => return ERROR,
        };
        if self.processes[p].locks.try_reserve(1).is_err() {
            return ERROR;
        }
        let Some(id) = id(&NEXT_SYNC) else {
            return ERROR;
        };
        self.processes[p].locks.push(SyncObject { id, kind });
        id
    }

    fn lock_index(&self, pid: u64, lock: u64) -> Option<(usize, usize)> {
        let p = self.process(pid)?;
        Some((
            p,
            self.processes[p].locks.iter().position(|l| l.id == lock)?,
        ))
    }

    fn would_deadlock(&self, pid: u64, caller: u64, mut owner: u64) -> bool {
        for _ in 0..=self.threads.len() {
            if owner == caller {
                return true;
            }
            let Some(t) = self.thread(owner) else {
                return false;
            };
            let State::WaitSync(lock) = self.threads[t].state else {
                return false;
            };
            let Some((p, l)) = self.lock_index(pid, lock) else {
                return false;
            };
            let SyncKind::Mutex { owner: Some(next) } = self.processes[p].locks[l].kind else {
                return false;
            };
            owner = next;
        }
        true
    }

    fn wait_lock(&mut self, pid: u64, tid: u64, lock: u64) -> Option<u64> {
        let (p, l) = self.lock_index(pid, lock)?;
        let t = self.thread(tid)?;
        match self.processes[p].locks[l].kind {
            SyncKind::Mutex { owner: None } => {
                self.processes[p].locks[l].kind = SyncKind::Mutex { owner: Some(tid) };
                return Some(0);
            }
            SyncKind::Mutex { owner: Some(owner) } if self.would_deadlock(pid, tid, owner) => {
                serial_write("AUNIVRA: MUTEX_DEADLOCK pid=0x");
                serial_hex(pid);
                serial_write(" tid=0x");
                serial_hex(tid);
                serial_write(" lock=0x");
                serial_hex(lock);
                serial_write(" owner=0x");
                serial_hex(owner);
                serial_write("\n");
                return Some(ERROR);
            }
            SyncKind::Semaphore { count } if count > 0 => {
                self.processes[p].locks[l].kind = SyncKind::Semaphore { count: count - 1 };
                return Some(0);
            }
            _ => {}
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.threads[t].wait_order = self.sequence;
        self.threads[t].state = State::WaitSync(lock);
        None
    }

    fn release_lock(&mut self, pid: u64, lock: u64, tid: u64) -> u64 {
        let Some((p, l)) = self.lock_index(pid, lock) else {
            return ERROR;
        };
        let waiter = self
            .threads
            .iter()
            .enumerate()
            .filter(|(_, t)| t.process == pid && t.state == State::WaitSync(lock))
            .min_by_key(|(_, t)| t.wait_order)
            .map(|(i, _)| i);
        match self.processes[p].locks[l].kind {
            SyncKind::Mutex { owner: Some(owner) } if owner == tid => {
                self.processes[p].locks[l].kind = SyncKind::Mutex {
                    owner: waiter.map(|i| self.threads[i].id),
                };
            }
            SyncKind::Semaphore { count } => {
                if waiter.is_none() {
                    let Some(count) = count.checked_add(1) else {
                        return ERROR;
                    };
                    self.processes[p].locks[l].kind = SyncKind::Semaphore { count };
                }
            }
            _ => return ERROR,
        }
        if let Some(i) = waiter {
            self.threads[i].frame.rax = 0;
            self.ready(i);
        }
        0
    }

    fn close_lock(&mut self, pid: u64, lock: u64) -> u64 {
        let Some((p, l)) = self.lock_index(pid, lock) else {
            return ERROR;
        };
        if self
            .threads
            .iter()
            .any(|t| t.process == pid && t.state == State::WaitSync(lock))
            || matches!(
                self.processes[p].locks[l].kind,
                SyncKind::Mutex { owner: Some(_) }
            )
        {
            return ERROR;
        }
        self.processes[p].locks.swap_remove(l);
        0
    }

    fn descriptor(&self, pid: u64, fd: usize) -> Option<Descriptor> {
        self.processes
            .get(self.process(pid)?)?
            .descriptors
            .get(fd)
            .copied()
            .flatten()
    }

    /// Poll up to 64 descriptors without consuming data or blocking the caller.
    fn poll_descriptors(&mut self, pid: u64, address: u64, count: u64) -> u64 {
        const READ: u16 = 1;
        const WRITE: u16 = 2;
        const ERROR_EVENT: u16 = 4;
        const HANGUP: u16 = 8;
        const INVALID: u16 = 16;
        if count > MAX_DESCRIPTORS as u64 { return ERROR; }
        let size = count as usize * 16;
        if size == 0 { return 0; }
        if !self.space(pid).is_some_and(|s| s.valid(address as usize, size, true)) { return ERROR; }
        let mut bytes = [0u8; MAX_DESCRIPTORS * 16];
        if self.read(pid, address, &mut bytes[..size]).is_err() { return ERROR; }
        if bytes[..size].chunks_exact(16).any(|entry| {
            u16::from_le_bytes([entry[8], entry[9]]) & !(READ | WRITE) != 0 || entry[12..16] != [0; 4]
        }) { return ERROR; }
        let mut ready = 0;
        for entry in bytes[..size].chunks_exact_mut(16) {
            let fd = u64::from_le_bytes(entry[..8].try_into().unwrap());
            let requested = u16::from_le_bytes([entry[8], entry[9]]);
            let descriptor = usize::try_from(fd).ok().and_then(|fd| self.descriptor(pid, fd));
            let (read, write, extra) = match descriptor {
                Some(Descriptor::Input) => (crate::input::console_ready(), false, 0),
                Some(Descriptor::Output | Descriptor::Error) => (false, true, 0),
                Some(Descriptor::File(id)) => match crate::vfs::lock().descriptor_access(id) {
                    Some(flags) => (flags & crate::vfs::READ != 0, flags & crate::vfs::WRITE != 0, 0),
                    None => (false, false, INVALID),
                },
                Some(Descriptor::PipeRead(id)) => match self.pipe_index(id) {
                    Some(i) => {
                        let closed = !self.pipe_end(id, true);
                        (self.pipes[i].len() != 0 || closed, false, if closed { HANGUP } else { 0 })
                    }
                    None => (false, false, INVALID),
                },
                Some(Descriptor::PipeWrite(id)) => match self.pipe_index(id) {
                    Some(i) if self.pipe_end(id, false) => (false, self.pipes[i].available() != 0, 0),
                    Some(_) => (false, false, HANGUP | ERROR_EVENT),
                    None => (false, false, INVALID),
                },
                Some(Descriptor::Socket(id)) => match crate::net::readiness(id) {
                    Some((read, write, closed)) => (read, write, if closed { HANGUP } else { 0 }),
                    None => (false, false, INVALID),
                },
                None => (false, false, INVALID),
            };
            let events = extra | if read && requested & READ != 0 { READ } else { 0 }
                | if write && requested & WRITE != 0 { WRITE } else { 0 };
            entry[10..12].copy_from_slice(&events.to_le_bytes());
            ready += u64::from(events != 0);
        }
        self.write(pid, address, &bytes[..size]).map_or(ERROR, |_| ready)
    }

    fn prune_pipes(&mut self) {
        let processes = &self.processes;
        self.pipes.retain(|pipe| {
            processes.iter().any(|p| {
                p.status.is_none()
                    && (p.descriptors.contains(&Some(Descriptor::PipeRead(pipe.id)))
                        || p.descriptors
                            .contains(&Some(Descriptor::PipeWrite(pipe.id))))
            })
        });
    }

    fn prune_files(&mut self) {
        let processes = &self.processes;
        crate::net::retain(|id| {
            processes.iter().any(|p| {
                p.status.is_none() && p.descriptors.contains(&Some(Descriptor::Socket(id)))
            })
        });
        crate::vfs::lock().retain_files(|id| {
            processes
                .iter()
                .any(|p| p.status.is_none() && p.descriptors.contains(&Some(Descriptor::File(id))))
        });
    }

    fn pipe_index(&self, id: u64) -> Option<usize> {
        self.pipes.iter().position(|p| p.id == id)
    }

    fn pipe_end(&self, id: u64, write: bool) -> bool {
        let end = if write {
            Descriptor::PipeWrite(id)
        } else {
            Descriptor::PipeRead(id)
        };
        self.processes
            .iter()
            .any(|p| p.status.is_none() && p.descriptors.contains(&Some(end)))
    }

    fn make_pipe(&mut self, pid: u64, address: u64) -> u64 {
        let Some(p) = self.process(pid) else {
            return ERROR;
        };
        let mut slots =
            (0..MAX_DESCRIPTORS).filter(|&i| self.processes[p].descriptors[i].is_none());
        let (Some(read), Some(write)) = (slots.next(), slots.next()) else {
            return ERROR;
        };
        if self.pipes.try_reserve(1).is_err() {
            return ERROR;
        }
        let Some(id) = id(&NEXT_PIPE) else {
            return ERROR;
        };
        let Ok(pipe) = try_box(Pipe::new(id)) else {
            return ERROR;
        };
        let mut result = [0u8; 16];
        result[..8].copy_from_slice(&(read as u64).to_le_bytes());
        result[8..].copy_from_slice(&(write as u64).to_le_bytes());
        if self.write(pid, address, &result).is_err() {
            return ERROR;
        }
        self.pipes.push(pipe);
        self.processes[p].descriptors[read] = Some(Descriptor::PipeRead(id));
        self.processes[p].descriptors[write] = Some(Descriptor::PipeWrite(id));
        0
    }

    fn duplicate(&mut self, pid: u64, fd: usize, target: u64) -> u64 {
        let Some(p) = self.process(pid) else {
            return ERROR;
        };
        let Some(descriptor) = self.descriptor(pid, fd) else {
            return ERROR;
        };
        let index = if target == ERROR {
            let Some(index) = self.processes[p]
                .descriptors
                .iter()
                .position(Option::is_none)
            else {
                return ERROR;
            };
            index
        } else {
            let Ok(index) = usize::try_from(target) else {
                return ERROR;
            };
            if index >= MAX_DESCRIPTORS {
                return ERROR;
            }
            index
        };
        self.processes[p].descriptors[index] = Some(descriptor);
        self.prune_pipes();
        self.prune_files();
        index as u64
    }

    /// Return None when the operation needs to wait for input or pipe space.
    fn perform_io(
        &mut self,
        pid: u64,
        fd: usize,
        address: u64,
        length: usize,
        write: bool,
    ) -> Option<u64> {
        let Some(descriptor) = self.descriptor(pid, fd) else {
            return Some(ERROR);
        };
        let count = length.min(1024);
        if count == 0 {
            return Some(0);
        }
        if !self
            .space(pid)
            .is_some_and(|s| s.valid(address as usize, count, !write))
        {
            return Some(ERROR);
        }
        match (descriptor, write) {
            (Descriptor::File(id), false) => {
                let mut bytes = [0u8; 1024];
                let Some(n) = crate::vfs::lock().peek(id, &mut bytes[..count]) else {
                    return Some(ERROR);
                };
                if self.write(pid, address, &bytes[..n]).is_err() {
                    return Some(ERROR);
                }
                Some(if crate::vfs::lock().advance(id, n).is_some() {
                    n as u64
                } else {
                    ERROR
                })
            }
            (Descriptor::File(id), true) => {
                let mut bytes = [0u8; 1024];
                if self.read(pid, address, &mut bytes[..count]).is_err() {
                    return Some(ERROR);
                }
                Some(
                    crate::vfs::lock()
                        .write(id, &bytes[..count])
                        .map_or(ERROR, |n| n as u64),
                )
            }
            (Descriptor::Input, false) => {
                for _ in 0..64 {
                    match crate::input::poll_event() {
                        Ok(Some(crate::input::Event::Key(key))) if key.pressed => {
                            let byte = if key.scan_code == 0x1c {
                                Some(b'\n')
                            } else if key.scan_code == 0x0e {
                                Some(8)
                            } else {
                                key.character
                            };
                            if let Some(byte) = byte {
                                return Some(if self.write(pid, address, &[byte]).is_ok() {
                                    1
                                } else {
                                    ERROR
                                });
                            }
                        }
                        Ok(Some(_)) => {}
                        Ok(None) => return None,
                        Err(_) => return Some(ERROR),
                    }
                }
                None
            }
            (Descriptor::Output | Descriptor::Error, true) => {
                let mut bytes = [0u8; 1024];
                if self.read(pid, address, &mut bytes[..count]).is_err() {
                    return Some(ERROR);
                }
                serial_write("AUNIVRA: USER_OUTPUT ");
                for &byte in &bytes[..count] {
                    aunivra_x86_io::serial_byte(byte);
                    let character = if byte == b'\n'
                        || byte == b'\r'
                        || byte == b'\t'
                        || byte.is_ascii_graphic()
                        || byte == b' '
                    {
                        byte as char
                    } else {
                        '.'
                    };
                    crate::graphics::print(format_args!("{}", character));
                }
                Some(count as u64)
            }
            (Descriptor::PipeRead(id), false) => {
                let Some(i) = self.pipe_index(id) else {
                    return Some(ERROR);
                };
                if self.pipes[i].len() == 0 {
                    return if self.pipe_end(id, true) {
                        None
                    } else {
                        Some(0)
                    };
                }
                let mut bytes = [0u8; 1024];
                let n = self.pipes[i].peek(&mut bytes[..count]);
                if self.write(pid, address, &bytes[..n]).is_err() {
                    return Some(ERROR);
                }
                self.pipes[i].consume(n);
                Some(n as u64)
            }
            (Descriptor::PipeWrite(id), true) => {
                let Some(i) = self.pipe_index(id) else {
                    return Some(ERROR);
                };
                if !self.pipe_end(id, false) {
                    return Some(ERROR);
                }
                let n = count.min(self.pipes[i].available());
                if n == 0 {
                    return None;
                }
                let mut bytes = [0u8; 1024];
                if self.read(pid, address, &mut bytes[..n]).is_err() {
                    return Some(ERROR);
                }
                Some(self.pipes[i].write(&bytes[..n]) as u64)
            }
            _ => Some(ERROR),
        }
    }

    fn wake_io(&mut self) {
        for i in 0..self.threads.len() {
            if let State::WaitIo {
                descriptor,
                address,
                length,
                write,
            } = self.threads[i].state
            {
                let pid = self.threads[i].process;
                if let Some(result) = self.perform_io(pid, descriptor, address, length, write) {
                    self.threads[i].frame.rax = result;
                    self.ready(i);
                }
            }
        }
        let processes = &self.processes;
        self.pipes.retain(|pipe| {
            processes.iter().any(|p| {
                p.status.is_none()
                    && (p.descriptors.contains(&Some(Descriptor::PipeRead(pipe.id)))
                        || p.descriptors
                            .contains(&Some(Descriptor::PipeWrite(pipe.id))))
            })
        });
    }

    /// Transfer up to 16 vectors. A blocked first vector waits like ordinary I/O.
    fn vectored_io(&mut self, pid: u64, tid: u64, f: Frame, write: bool) -> Option<u64> {
        let Ok(fd) = usize::try_from(f.rdi) else { return Some(ERROR); };
        if f.rdx > 16 || self.descriptor(pid, fd).is_none() { return Some(ERROR); }
        let count = f.rdx as usize;
        let mut vectors = [0u8; 16 * 16];
        if self.read(pid, f.rsi, &mut vectors[..count * 16]).is_err() { return Some(ERROR); }
        for vector in vectors[..count * 16].chunks_exact(16) {
            let address = u64::from_le_bytes(vector[..8].try_into().unwrap());
            let length = u64::from_le_bytes(vector[8..].try_into().unwrap());
            if length > 1024 || !self.space(pid).is_some_and(|s| s.valid(address as usize, length as usize, !write)) {
                return Some(ERROR);
            }
        }
        let mut total = 0;
        for vector in vectors[..count * 16].chunks_exact(16) {
            let address = u64::from_le_bytes(vector[..8].try_into().unwrap());
            let length = u64::from_le_bytes(vector[8..].try_into().unwrap()) as usize;
            if length == 0 { continue; }
            match self.perform_io(pid, fd, address, length, write) {
                Some(ERROR) => return Some(if total == 0 { ERROR } else { total }),
                Some(n) => {
                    total += n;
                    if n < length as u64 { break; }
                }
                None if total != 0 => break,
                None => {
                    let Some(t) = self.thread(tid) else { return Some(ERROR); };
                    self.sequence = self.sequence.wrapping_add(1);
                    self.threads[t].wait_order = self.sequence;
                    self.threads[t].state = State::WaitIo { descriptor: fd, address, length, write };
                    return None;
                }
            }
        }
        Some(total)
    }

    // Process messages are bounded and restricted to a process and its direct family.
    fn send_message(&mut self, sender: u64, target: u64, address: u64, length: u64) -> u64 {
        let Some(p) = self.process(target) else {
            return ERROR;
        };
        let Some(s) = self.process(sender) else {
            return ERROR;
        };
        if self.processes[p].status.is_some()
            || !(target == sender
                || self.processes[p].parent == sender
                || self.processes[s].parent == target)
            || length == 0
            || length > MESSAGE_BYTES as u64
            || self.processes[p].messages.len() >= MESSAGE_LIMIT
        {
            return ERROR;
        }
        let mut message = Message {
            sender,
            length: length as usize,
            bytes: [0; MESSAGE_BYTES],
        };
        if self
            .read(sender, address, &mut message.bytes[..message.length])
            .is_err()
            || self.processes[p].messages.try_reserve(1).is_err()
        {
            return ERROR;
        }
        self.processes[p].messages.push(message);
        if let Some(i) = self
            .threads
            .iter()
            .enumerate()
            .filter(|(_, t)| t.process == target && matches!(t.state, State::WaitMessage { .. }))
            .min_by_key(|(_, t)| t.wait_order)
            .map(|(i, _)| i)
        {
            let State::WaitMessage { address, capacity } = self.threads[i].state else {
                unreachable!()
            };
            let tid = self.threads[i].id;
            let result = self.receive_message(target, tid, address, capacity);
            self.threads[i].frame.rax = result;
            self.ready(i);
        }
        0
    }

    // The sender PID is returned in RDX. A short buffer leaves the message queued.
    fn receive_message(&mut self, pid: u64, tid: u64, address: u64, capacity: usize) -> u64 {
        let Some(p) = self.process(pid) else {
            return ERROR;
        };
        let Some(message) = self.processes[p].messages.first().copied() else {
            return ERROR;
        };
        if message.length > capacity
            || self
                .write(pid, address, &message.bytes[..message.length])
                .is_err()
        {
            return ERROR;
        }
        self.processes[p].messages.remove(0);
        if let Some(t) = self.thread(tid) {
            self.threads[t].frame.rdx = message.sender;
        }
        message.length as u64
    }

    fn vfs_call(&mut self, pid: u64, f: Frame) -> u64 {
        let Some(p) = self.process(pid) else {
            return ERROR;
        };
        let uid = self.processes[p].uid;
        let gid = self.processes[p].gid;
        let credentials = crate::vfs::Credentials { uid, gid };
        if f.rax == 79 { return gid; }
        if f.rax == 80 {
            if f.rdi > u32::MAX as u64 || gid != f.rdi
                && (uid != 0 || self.processes[p].capabilities & CAP_IDENTITY == 0) {
                crate::security_audit::record(crate::security_audit::Event::PermissionDenied, pid, 80);
                return ERROR;
            }
            self.processes[p].gid = f.rdi;
            return 0;
        }
        if f.rax == 48 {
            return uid;
        }
        if f.rax == 49 {
            if f.rdi > u32::MAX as u64 || uid != f.rdi
                && (uid != 0 || self.processes[p].capabilities & CAP_IDENTITY == 0) {
                crate::security_audit::record(crate::security_audit::Event::PermissionDenied, pid, 49);
                return ERROR;
            }
            if uid == 0 && gid == 0 && f.rdi != 0 { self.processes[p].gid = f.rdi; }
            if f.rdi != 0 { self.processes[p].capabilities = 0; }
            self.processes[p].uid = f.rdi;
            return 0;
        }
        if f.rax == 42 {
            let Some(Descriptor::File(id)) = self.descriptor(pid, f.rdi as usize) else {
                return ERROR;
            };
            return crate::vfs::lock()
                .seek(id, f.rsi as i64, f.rdx)
                .unwrap_or(ERROR);
        }
        let length = f.rsi as usize;
        if length == 0 || length > 255 {
            return ERROR;
        }
        let mut path = [0u8; 255];
        if self.read(pid, f.rdi, &mut path[..length]).is_err() {
            return ERROR;
        }
        let path = &path[..length];
        let result = match f.rax {
            41 => {
                let Some(fd) = self.processes[p]
                    .descriptors
                    .iter()
                    .position(Option::is_none)
                else {
                    return ERROR;
                };
                let Some(id) = crate::vfs::lock().open(path, credentials, f.rdx, f.r10) else {
                    return denied(pid, f.rax);
                };
                self.processes[p].descriptors[fd] = Some(Descriptor::File(id));
                fd as u64
            }
            43 => crate::vfs::lock()
                .mkdir(path, credentials, f.rdx)
                .map_or(ERROR, |_| 0),
            44 if f.rdx <= 1 => crate::vfs::lock()
                .remove(path, credentials, f.rdx == 1)
                .map_or(ERROR, |_| 0),
            45 => {
                let Some(stat) = crate::vfs::lock().stat(path, credentials) else {
                    return denied(pid, f.rax);
                };
                let bytes = unsafe {
                    core::slice::from_raw_parts(stat.as_ptr().cast::<u8>(), size_of_val(&stat))
                };
                self.write(pid, f.rdx, bytes).map_or(ERROR, |_| 0)
            }
            97 => {
                let Some(capacity) = crate::vfs::lock().capacity(path, credentials) else {
                    return denied(pid, f.rax);
                };
                let bytes = unsafe {
                    core::slice::from_raw_parts(capacity.as_ptr().cast::<u8>(), size_of_val(&capacity))
                };
                self.write(pid, f.rdx, bytes).map_or(ERROR, |_| 0)
            }
            46 => crate::vfs::lock()
                .chmod(path, credentials, f.rdx)
                .map_or(ERROR, |_| 0),
            47 => {
                let capacity = f.r10 as usize;
                let mut bytes = [0u8; 2048];
                if capacity == 0 || capacity > bytes.len() {
                    return ERROR;
                }
                let Some(n) = crate::vfs::lock().list(path, credentials, &mut bytes[..capacity]) else {
                    return denied(pid, f.rax);
                };
                self.write(pid, f.rdx, &bytes[..n])
                    .map_or(ERROR, |_| n as u64)
            }
            74 => {
                let Some(times) = crate::vfs::lock().stat_times(path, credentials) else {
                    return denied(pid, f.rax);
                };
                let bytes = unsafe {
                    core::slice::from_raw_parts(times.as_ptr().cast::<u8>(), size_of_val(&times))
                };
                self.write(pid, f.rdx, bytes).map_or(ERROR, |_| 0)
            }
            82 => crate::vfs::lock().group(path, credentials).unwrap_or(ERROR),
            83 => {
                if uid != 0 || self.processes[p].capabilities & CAP_IDENTITY == 0 {
                    crate::security_audit::record(crate::security_audit::Event::PermissionDenied, pid, 83);
                    return ERROR;
                }
                crate::vfs::lock().set_group(path, credentials, f.rdx).map_or(ERROR, |_| 0)
            }
            _ => ERROR,
        };
        if result == ERROR {
            denied(pid, f.rax)
        } else {
            result
        }
    }

    fn network_call(&mut self, pid: u64, f: Frame) -> u64 {
        let Some(p) = self.process(pid) else {
            return ERROR;
        };
        let uid = self.processes[p].uid;
        if f.rax == 66 {
            if uid != 0 || self.processes[p].capabilities & CAP_NETWORK == 0 {
                crate::security_audit::record(crate::security_audit::Event::PermissionDenied, pid, 66);
                return ERROR;
            }
            let mut bytes = [0; 12];
            if self.read(pid, f.rdi, &mut bytes).is_err() { return ERROR; }
            let address = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
            let mask = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
            let gateway = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
            return crate::net::configure(address, mask, gateway).map_or(ERROR, |_| 0);
        }
        if f.rax == 67 {
            let Some(mac) = crate::virtio_net::mac() else { return ERROR; };
            return self.write(pid, f.rdi, &mac).map_or(ERROR, |_| 0);
        }
        if f.rax == 87 {
            let Some(values) = crate::net::statistics() else { return ERROR; };
            // SAFETY: the array contains six contiguous initialized u64 values.
            let bytes = unsafe { core::slice::from_raw_parts(values.as_ptr().cast::<u8>(), size_of_val(&values)) };
            return self.write(pid, f.rdi, bytes).map_or(ERROR, |_| 0);
        }
        if f.rax == 53 {
            if f.rdi != 2 || !matches!(f.rsi, 1 | 2) {
                return ERROR;
            }
            let Some(fd) = self.processes[p]
                .descriptors
                .iter()
                .position(Option::is_none)
            else {
                return ERROR;
            };
            let Some(id) = crate::net::socket(f.rsi) else {
                return ERROR;
            };
            self.processes[p].descriptors[fd] = Some(Descriptor::Socket(id));
            return fd as u64;
        }
        if f.rax == 57 {
            return u32::try_from(f.rdi)
                .ok()
                .and_then(crate::net::echo)
                .map_or(ERROR, |_| 0);
        }
        let Some(Descriptor::Socket(id)) = self.descriptor(pid, f.rdi as usize) else {
            return ERROR;
        };
        match f.rax {
            68 => crate::net::state(id).unwrap_or(ERROR),
            54 => {
                let (Ok(ip), Ok(port)) = (u32::try_from(f.rsi), u16::try_from(f.rdx)) else {
                    return ERROR;
                };
                if uid != 0 && port != 0 && port < 1024 {
                    return denied(pid, f.rax);
                }
                crate::net::bind(id, ip, port, uid).map_or(ERROR, |_| 0)
            }
            55 => {
                let length = f.rdx as usize;
                if length > crate::net::MAX_PAYLOAD || f.r10 >> 48 != 0 {
                    return ERROR;
                }
                let mut bytes = [0; crate::net::MAX_PAYLOAD];
                if self.read(pid, f.rsi, &mut bytes[..length]).is_err() {
                    return ERROR;
                }
                let dst = crate::net::Endpoint {
                    address: (f.r10 >> 16) as u32,
                    port: f.r10 as u16,
                    reserved: 0,
                };
                crate::net::send(id, dst, &bytes[..length], uid).map_or(ERROR, |n| n as u64)
            }
            56 => {
                let length = f.rdx as usize;
                if length > crate::net::MAX_PAYLOAD {
                    return ERROR;
                }
                let mut bytes = [0; crate::net::MAX_PAYLOAD];
                let Some((n, source)) = crate::net::peek(id, &mut bytes[..length]) else {
                    return ERROR;
                };
                if self.write(pid, f.rsi, &bytes[..n]).is_err() {
                    return ERROR;
                }
                if f.r10 != 0 {
                    let mut endpoint = [0; 8];
                    endpoint[..4].copy_from_slice(&source.address.to_le_bytes());
                    endpoint[4..6].copy_from_slice(&source.port.to_le_bytes());
                    if self.write(pid, f.r10, &endpoint).is_err() {
                        return ERROR;
                    }
                }
                if length != 0 {
                    crate::net::consume(id, n);
                }
                n as u64
            }
            60 => crate::net::connect(id, f.rsi, f.rdx).map_or(ERROR, |_| 0),
            61 => crate::net::listen(id, f.rsi).map_or(ERROR, |_| 0),
            62 => {
                let Some(fd) = self.processes[p]
                    .descriptors
                    .iter()
                    .position(Option::is_none)
                else {
                    return ERROR;
                };
                let Some(child) = crate::net::accept(id) else {
                    return ERROR;
                };
                self.processes[p].descriptors[fd] = Some(Descriptor::Socket(child));
                fd as u64
            }
            63 => crate::net::shutdown(id).map_or(ERROR, |_| 0),
            _ => ERROR,
        }
    }

    fn syscall(&mut self, tid: u64, f: Frame) -> bool {
        let Some(t) = self.thread(tid) else {
            return false;
        };
        let pid = self.threads[t].process;
        let Some(p) = self.process(pid) else { return false; };
        crate::trace::record(crate::trace::SYSCALL, pid, f.rax);
        if f.rax < 128 && self.processes[p].syscall_filter[(f.rax / 64) as usize] & (1 << (f.rax % 64)) == 0 {
            crate::security_audit::record(crate::security_audit::Event::PermissionDenied, pid, f.rax);
            self.result(tid, ERROR);
            return true;
        }
        let result = match f.rax {
            0 => {
                if pid == self.root {
                    serial_write("AUNIVRA: USER_EXIT status=0x");
                    serial_hex(f.rdi);
                    serial_write("\n");
                }
                self.end_process(pid, f.rdi);
                return false;
            }
            1 => {
                let len = f.rsi as usize;
                let mut bytes = [0u8; 1024];
                if len > bytes.len() || self.read(pid, f.rdi, &mut bytes[..len]).is_err() {
                    ERROR
                } else {
                    serial_write("AUNIVRA: USER_OUTPUT ");
                    for &byte in &bytes[..len] {
                        aunivra_x86_io::serial_byte(byte);
                        let character = if byte == b'\n'
                            || byte == b'\r'
                            || byte == b'\t'
                            || byte.is_ascii_graphic()
                            || byte == b' '
                        {
                            byte as char
                        } else {
                            '.'
                        };
                        crate::graphics::print(format_args!("{}", character));
                    }
                    0
                }
            }
            2 => self.input_call(pid, f.rdi),
            3..=5 => self.file_call(pid, &f),
            6 => {
                crate::graphics::clear_console();
                0
            }
            7 => {
                crate::graphics::backspace();
                0
            }
            // The existing shell's run call waits for the child.
            8 | 11 => match self.load_path(pid, f.rdi, f.rsi) {
                Ok(child) if f.rax == 8 => {
                    self.threads[t].state = State::WaitProcess(child);
                    return false;
                }
                Ok(child) => child,
                Err(()) => ERROR,
            },
            9 => {
                self.threads[t].frame.rax = 0;
                self.ready(t);
                return false;
            }
            10 => {
                if f.rdi > i64::MAX as u64 {
                    ERROR
                } else {
                    self.threads[t].frame.rax = 0;
                    self.threads[t].state = State::Sleeping(clock().wrapping_add(f.rdi));
                    return false;
                }
            }
            12 => {
                let Some(p) = self.process(f.rdi) else {
                    self.result(tid, ERROR);
                    return true;
                };
                if self.processes[p].parent != pid {
                    ERROR
                } else if let Some(status) = self.processes[p].status {
                    self.processes.swap_remove(p);
                    status
                } else {
                    self.threads[t].state = State::WaitProcess(f.rdi);
                    return false;
                }
            }
            13 => self
                .create_thread(
                    pid,
                    f.rdi as usize,
                    f.rsi as usize,
                    self.threads[t].priority,
                )
                .unwrap_or(ERROR),
            14 => {
                self.end_thread(tid, f.rdi);
                return false;
            }
            15 => {
                let Some(p) = self.process(pid) else {
                    self.result(tid, ERROR);
                    return true;
                };
                if f.rdi == tid {
                    ERROR
                } else if let Some(i) = self.processes[p]
                    .completed
                    .iter()
                    .position(|&(id, _)| id == f.rdi)
                {
                    self.processes[p].completed.swap_remove(i).1
                } else if self
                    .threads
                    .iter()
                    .any(|t| t.id == f.rdi && t.process == pid)
                    && !self
                        .threads
                        .iter()
                        .any(|t| t.state == State::WaitThread(f.rdi))
                {
                    self.threads[t].state = State::WaitThread(f.rdi);
                    return false;
                } else {
                    ERROR
                }
            }
            16 => match f.rdi {
                0 => pid,
                1 => tid,
                2 => self
                    .process(pid)
                    .map_or(ERROR, |p| self.processes[p].parent),
                _ => ERROR,
            },
            17 => {
                if f.rdi > 7 {
                    ERROR
                } else {
                    self.threads[t].priority = f.rdi as u8;
                    0
                }
            }
            18 => self.create_sync(pid, f.rdi, f.rsi),
            19 => match self.wait_lock(pid, tid, f.rdi) {
                Some(result) => result,
                None => return false,
            },
            20 => self.release_lock(pid, f.rdi, tid),
            21 => self.close_lock(pid, f.rdi),
            22 => {
                let values = [
                    self.processes.iter().filter(|p| p.status.is_none()).count() as u64,
                    self.threads.len() as u64,
                    crate::heap::mapped_bytes() as u64,
                    self.switches,
                    self.syscalls,
                    self.syscall_cycles,
                    self.switch_cycles,
                    self.switch_samples,
                    self.process(pid)
                        .and_then(|p| self.processes[p].space.as_ref())
                        .map_or(0, |s| s.owned_bytes() as u64),
                ];
                let bytes = unsafe {
                    core::slice::from_raw_parts(values.as_ptr().cast::<u8>(), size_of_val(&values))
                };
                if self.write(pid, f.rdi, bytes).is_ok() {
                    0
                } else {
                    ERROR
                }
            }
            // The boot CPU is the only available affinity target until SMP starts.
            23 => {
                if f.rdi == 1 {
                    0
                } else {
                    ERROR
                }
            }
            24 => {
                if !(1..=100).contains(&f.rdi) {
                    ERROR
                } else {
                    self.threads[t].slice = f.rdi;
                    0
                }
            }
            25 => clock(),
            26 => self.send_message(pid, f.rdi, f.rsi, f.rdx),
            27 => {
                let capacity = f.rsi as usize;
                if capacity == 0
                    || capacity > MESSAGE_BYTES
                    || !self
                        .space(pid)
                        .is_some_and(|s| s.valid(f.rdi as usize, capacity, true))
                {
                    ERROR
                } else if self
                    .process(pid)
                    .is_some_and(|p| !self.processes[p].messages.is_empty())
                {
                    self.receive_message(pid, tid, f.rdi, capacity)
                } else {
                    self.sequence = self.sequence.wrapping_add(1);
                    self.threads[t].wait_order = self.sequence;
                    self.threads[t].state = State::WaitMessage {
                        address: f.rdi,
                        capacity,
                    };
                    return false;
                }
            }
            28 => match self.thread(f.rdi) {
                Some(i)
                    if self.threads[i].process == pid
                        && matches!(self.threads[i].state, State::Sleeping(_)) =>
                {
                    self.threads[i].frame.rax = 0;
                    self.ready(i);
                    0
                }
                _ => ERROR,
            },
            30 => 1, // ABI version
            31 => {
                let size = f.rdi.checked_add(4095).map(|n| n & !4095);
                let allowed = self.process(pid).and_then(|p| {
                    let used = self.processes[p].space.as_ref()?.reserved_bytes() as u64;
                    used.checked_add(size?).filter(|&n| n <= self.processes[p].limits[0])
                }).is_some();
                if f.rsi > 3 || !allowed {
                    ERROR
                } else {
                    self.space_mut(pid)
                        .and_then(|s| {
                            s.map_anonymous(f.rdi as usize, f.rsi & 1 != 0, f.rsi & 2 != 0)
                                .ok()
                        })
                        .map_or(ERROR, |address| address as u64)
                }
            }
            32 => self
                .space_mut(pid)
                .and_then(|s| s.unmap_anonymous(f.rdi as usize, f.rsi as usize).ok())
                .map_or(ERROR, |_| 0),
            33 => self.fork(pid, tid, f).unwrap_or(ERROR),
            34 | 35 => {
                let Ok(fd) = usize::try_from(f.rdi) else {
                    self.result(tid, ERROR);
                    return true;
                };
                let write = f.rax == 35;
                let length = f.rdx as usize;
                match self.perform_io(pid, fd, f.rsi, length, write) {
                    Some(result) => result,
                    None => {
                        self.sequence = self.sequence.wrapping_add(1);
                        self.threads[t].wait_order = self.sequence;
                        self.threads[t].state = State::WaitIo {
                            descriptor: fd,
                            address: f.rsi,
                            length,
                            write,
                        };
                        return false;
                    }
                }
            }
            36 => self.make_pipe(pid, f.rdi),
            37 => {
                let Some(p) = self.process(pid) else {
                    self.result(tid, ERROR);
                    return true;
                };
                match self.processes[p].descriptors.get_mut(f.rdi as usize) {
                    Some(slot) if slot.is_some() => {
                        *slot = None;
                        self.prune_pipes();
                        self.prune_files();
                        0
                    }
                    _ => ERROR,
                }
            }
            38 => self.duplicate(pid, f.rdi as usize, f.rsi),
            39 | 40 => self.start_program(pid, tid, f, f.rax == 40),
            41..=49 | 74 | 79 | 80 | 82 | 83 | 97 => self.vfs_call(pid, f),
            50 => u64::from(!crate::persist::sync()) * ERROR,
            51 => {
                let Some(device) = crate::pci::devices().nth(f.rdi as usize) else {
                    self.result(tid, ERROR);
                    return true;
                };
                let mut bytes = [0u8; 12];
                bytes[..2].copy_from_slice(&device.vendor.to_le_bytes());
                bytes[2..4].copy_from_slice(&device.device.to_le_bytes());
                bytes[4..].copy_from_slice(&[
                    device.address.bus,
                    device.address.device,
                    device.address.function,
                    device.class,
                    device.subclass,
                    device.interface,
                    device.revision,
                    device.header,
                ]);
                self.write(pid, f.rsi, &bytes).map_or(ERROR, |_| 0)
            }
            52 => crate::pci::devices().count() as u64,
            53..=57 | 60..=63 | 66..=68 | 87 => self.network_call(pid, f),
            58 => {
                if f.rsi > 256 {
                    ERROR
                } else {
                    let mut bytes = [0u8; 256];
                    let output = &mut bytes[..f.rsi as usize];
                    if crate::security::random(output).is_some()
                        && self.write(pid, f.rdi, output).is_ok()
                    {
                        0
                    } else {
                        ERROR
                    }
                }
            }
            59 => crate::security::features(),
            64 => {
                let values = crate::storage::cache_statistics();
                let bytes = unsafe {
                    core::slice::from_raw_parts(values.as_ptr().cast::<u8>(), size_of_val(&values))
                };
                self.write(pid, f.rdi, bytes).map_or(ERROR, |_| 0)
            }
            65 => {
                let values = crate::process_vm::pressure_statistics();
                let bytes = unsafe {
                    core::slice::from_raw_parts(values.as_ptr().cast::<u8>(), size_of_val(&values))
                };
                self.write(pid, f.rdi, bytes).map_or(ERROR, |_| 0)
            }
            69 => crate::timer::monotonic_ns(),
            70 => crate::timer::resolution_ns(),
            73 => {
                let allowed = self.process(pid).and_then(|p| {
                    let used = self.processes[p].space.as_ref()?.reserved_bytes() as u64;
                    used.checked_add(2 << 20).filter(|&n| n <= self.processes[p].limits[0])
                }).is_some();
                if f.rdi > 1 || !allowed {
                    ERROR
                } else {
                    self.space_mut(pid)
                        .and_then(|s| s.map_large(f.rdi != 0).ok())
                        .map_or(ERROR, |address| address as u64)
                }
            }
            71 => self.resource_limit(pid, f.rdi, f.rsi, f.rdx),
            72 => {
                let Some(values) = self.process_statistics(pid) else { self.result(tid, ERROR); return true; };
                let bytes = unsafe { core::slice::from_raw_parts(values.as_ptr().cast::<u8>(), size_of_val(&values)) };
                self.write(pid, f.rdi, bytes).map_or(ERROR, |_| 0)
            }
            75 => crate::rtc::unix_ns().unwrap_or(ERROR),
            76 => self.space_mut(pid)
                .and_then(|space| space.protect_anonymous(f.rdi as usize, f.rsi as usize, f.rdx).ok())
                .map_or(ERROR, |_| 0),
            77 => self.poll_descriptors(pid, f.rdi, f.rsi),
            78 | 88 => {
                let allowed = self.process(pid).and_then(|p| {
                    let used = self.processes[p].space.as_ref()?.reserved_bytes() as u64;
                    let size = f.rdx.checked_add(4095)? & !4095;
                    used.checked_add(size).filter(|&n| n <= self.processes[p].limits[0])
                }).is_some();
                let file = usize::try_from(f.rdi).ok()
                    .and_then(|fd| self.descriptor(pid, fd))
                    .and_then(|descriptor| match descriptor {
                        Descriptor::File(handle) => crate::vfs::lock().map_snapshot(handle),
                        _ => None,
                    });
                if !allowed {
                    ERROR
                } else {
                    file.and_then(|data| self.space_mut(pid)?.map_file(data, f.rsi as usize, f.rdx as usize, f.rax == 88).ok())
                        .map_or(ERROR, |address| address as u64)
                }
            }
            89 => {
                let values = crate::process_vm::shared_file_statistics();
                let bytes = unsafe {
                    core::slice::from_raw_parts(values.as_ptr().cast::<u8>(), size_of_val(&values))
                };
                self.write(pid, f.rdi, bytes).map_or(ERROR, |_| 0)
            }
            90 | 91 if self.processes[p].uid != 0 || self.processes[p].capabilities & CAP_AUDIT == 0 => {
                denied(pid, f.rax)
            }
            90 => u64::from(!crate::trace::configure(f.rdi)) * ERROR,
            91 => match crate::trace::read(f.rdi) {
                Some(record) => {
                    let bytes = unsafe {
                        core::slice::from_raw_parts(record.as_ptr().cast::<u8>(), size_of_val(&record))
                    };
                    self.write(pid, f.rsi, bytes).map_or(ERROR, |_| record[0] + 1)
                }
                None => 0,
            },
            92 => {
                let values = crate::trace::interrupt_statistics();
                let bytes = unsafe {
                    core::slice::from_raw_parts(values.as_ptr().cast::<u8>(), size_of_val(&values))
                };
                self.write(pid, f.rdi, bytes).map_or(ERROR, |_| 0)
            }
            93 => u32::try_from(f.rdi).ok().and_then(|ip| crate::net::begin_ping(pid, ip)).unwrap_or(ERROR),
            94 => crate::net::poll_ping(pid, f.rdi).unwrap_or(ERROR),
            95 | 96 => match self.vectored_io(pid, tid, f, f.rax == 96) {
                Some(result) => result,
                None => return false,
            },
            98 => {
                if self.processes[p].uid != 0 || self.processes[p].capabilities & CAP_AUDIT == 0 {
                    crate::security_audit::record(crate::security_audit::Event::PermissionDenied, pid, 98);
                    ERROR
                } else {
                    u64::from(!crate::vfs::lock().consistent()) * ERROR
                }
            }
            99 => {
                let values = crate::net::diagnostics();
                let bytes = unsafe {
                    core::slice::from_raw_parts(values.as_ptr().cast::<u8>(), size_of_val(&values))
                };
                self.write(pid, f.rdi, bytes).map_or(ERROR, |_| 0)
            }
            // Read one bounded audit record. Only the kernel can modify records.
            81 => {
                if self.processes[p].uid != 0 || self.processes[p].capabilities & CAP_AUDIT == 0 {
                    crate::security_audit::record(crate::security_audit::Event::PermissionDenied, pid, 81);
                    ERROR
                } else if let Some(record) = crate::security_audit::read(f.rdi) {
                    let bytes = unsafe { core::slice::from_raw_parts(record.as_ptr().cast::<u8>(), size_of_val(&record)) };
                    self.write(pid, f.rsi, bytes).map_or(ERROR, |_| record[0] + 1)
                } else { 0 }
            }
            // Filters and capabilities can only be reduced and are inherited by children.
            84 => {
                let old = self.processes[p].syscall_filter;
                if f.rdi & 1 == 0 || f.rdi & !old[0] != 0 || f.rsi & !old[1] != 0 { ERROR }
                else { self.processes[p].syscall_filter = [f.rdi, f.rsi]; 0 }
            }
            85 => {
                if f.rdi & !self.processes[p].capabilities != 0 { ERROR }
                else { self.processes[p].capabilities = f.rdi; 0 }
            }
            86 => self.processes[p].capabilities,
            29 => {
                if f.rdi > 7 {
                    ERROR
                } else {
                    if let Some(p) = self.process(pid) {
                        self.processes[p].priority = f.rdi as u8;
                    }
                    for thread in &mut self.threads {
                        if thread.process == pid {
                            thread.priority = f.rdi as u8;
                        }
                    }
                    0
                }
            }
            _ => {
                crate::security_audit::record(crate::security_audit::Event::InvalidSyscall, pid, f.rax.min(0xffff));
                ERROR
            }
        };
        self.result(tid, result);
        true
    }
}

use core::mem::{size_of, size_of_val};

/// Request cancellation at the next user/kernel transition.
pub fn cancel_from_keyboard() {
    if RUNNING.load(Ordering::Acquire) {
        CANCEL.store(true, Ordering::Release);
    }
}

pub fn take_interrupted() -> bool {
    INTERRUPTED.swap(false, Ordering::AcqRel)
}

fn disable_interrupts() -> bool {
    let flags: u64;
    unsafe { asm!("pushfq", "pop {}", "cli", out(reg) flags, options(nostack)) };
    flags & (1 << 9) != 0
}

fn restore_interrupts(enabled: bool) {
    if enabled {
        unsafe { asm!("sti", options(nostack)) };
    }
}

/// Run an isolated process and its descendants on the boot CPU.
pub fn run(image: &[u8], kernel_root: u64) -> bool {
    if crate::user_process::parse_elf(image).is_none() {
        serial_line("AUNIVRA: USER_ELF_INVALID");
        return false;
    }
    let interrupts = disable_interrupts();
    context::initialize_extended_state();
    if !crate::vfs::initialize() {
        restore_interrupts(interrupts);
        serial_line("AUNIVRA: VFS_INIT_FAILED");
        return false;
    }
    crate::persist::mount();
    crate::heap::drain_quarantine();
    let baseline = crate::PAGE_ALLOCATOR.lock().allocated_bytes();
    let baseline_heap = crate::heap::mapped_bytes() as u64;
    let mut scheduler = Scheduler::new(kernel_root);
    let root = match scheduler.spawn(image, 0, crate::startup::EMPTY) {
        Ok(pid) => pid,
        Err(()) => {
            drop(scheduler);
            restore_interrupts(interrupts);
            serial_line("AUNIVRA: USER_SPACE_CREATE_FAILED");
            return false;
        }
    };
    scheduler.root = root;
    serial_line("AUNIVRA: USER_ADDRESS_SPACE_READY");
    serial_line("AUNIVRA: USER_PROCESS_ENTER");
    CANCEL.store(false, Ordering::Release);
    INTERRUPTED.store(false, Ordering::Release);
    RUNNING.store(true, Ordering::Release);
    let mut current = None;
    let mut previous = None;
    while scheduler
        .process(root)
        .is_some_and(|p| scheduler.processes[p].status.is_none())
    {
        let tid = match current.or_else(|| scheduler.choose()) {
            Some(tid) => tid,
            None => {
                if !scheduler.threads.iter().any(|t| {
                    matches!(t.state, State::Sleeping(_))
                        || matches!(t.state, State::WaitIo { descriptor, write: false, .. }
                        if scheduler.descriptor(t.process, descriptor) == Some(Descriptor::Input))
                }) {
                    serial_line("AUNIVRA: SCHEDULER_DEADLOCK");
                    scheduler.end_process(root, ERROR);
                    break;
                }
                // HPET supplies a one-shot deadline when no network polling is needed.
                let deadline = scheduler.threads.iter().filter_map(|thread| match thread.state {
                    State::Sleeping(tick) => Some(tick.saturating_mul(1_000_000_000 / crate::timer::TICKS_PER_SECOND)),
                    _ => None,
                }).min();
                let tickless = !crate::net::needs_poll() && crate::hpet::begin_idle(deadline);
                unsafe { asm!("sti", "hlt", "cli", options(nostack)) };
                if tickless {
                    crate::hpet::end_idle();
                }
                crate::net::tick();
                continue;
            }
        };
        let Some(index) = scheduler.thread(tid) else {
            current = None;
            continue;
        };
        let pid = scheduler.threads[index].process;
        let Some(root_table) = scheduler.space(pid).map(|s| s.root()) else {
            current = None;
            continue;
        };
        let mut return_frame = scheduler.threads[index].frame;
        if !scheduler.space(pid).is_some_and(|space| return_frame.prepare_user_return(space)) {
            crate::security_audit::record(crate::security_audit::Event::InvalidReturn, pid, tid);
            scheduler.end_process(pid, ERROR);
            current = None;
            continue;
        }
        scheduler.threads[index].frame = return_frame;
        let start = cycles();
        if previous != Some(tid) {
            if let Some(old) = previous.and_then(|id| scheduler.thread(id)) {
                context::save_extended(&mut scheduler.threads[old].extended);
            }
            context::restore_extended(&scheduler.threads[index].extended);
            scheduler.switches = scheduler.switches.wrapping_add(1);
            scheduler.switch_cycles = scheduler
                .switch_cycles
                .wrapping_add(cycles().wrapping_sub(start));
            scheduler.switch_samples = scheduler.switch_samples.wrapping_add(1);
            previous = Some(tid);
        }
        crate::emergency_stack::set_kernel_stack(scheduler.threads[index].kernel_stack.top());
        let entered_ns = crate::timer::monotonic_ns();
        let frame =
            unsafe { context::enter(&scheduler.threads[index].frame, root_table, kernel_root) };
        let elapsed_ns = crate::timer::monotonic_ns().saturating_sub(entered_ns);
        if let Some(p) = scheduler.process(pid) {
            scheduler.processes[p].cpu_ns = scheduler.processes[p].cpu_ns.saturating_add(elapsed_ns);
        }
        scheduler.threads[index].frame = frame;
        current = Some(tid);

        if frame.vector == context::TIMER {
            crate::timer::timer_irq();
            crate::net::tick();
        }
        if CANCEL.swap(false, Ordering::AcqRel) {
            INTERRUPTED.store(true, Ordering::Release);
            serial_line("AUNIVRA: USER_PROCESS_SIGINT");
            scheduler.end_process(pid, ERROR);
            current = None;
            continue;
        }
        match frame.vector {
            context::TIMER => {
                if scheduler.threads[index].remaining > 1 {
                    scheduler.threads[index].remaining -= 1;
                } else {
                    scheduler.ready(index);
                    current = None;
                }
            }
            context::SYSCALL => {
                let start = cycles();
                let resume = scheduler.syscall(tid, frame);
                scheduler.syscalls = scheduler.syscalls.wrapping_add(1);
                scheduler.syscall_cycles = scheduler
                    .syscall_cycles
                    .wrapping_add(cycles().wrapping_sub(start));
                if !resume {
                    current = None;
                }
            }
            14 => {
                let address: usize;
                unsafe { asm!("mov {}, cr2", out(reg) address, options(nostack, preserves_flags)) };
                if !scheduler
                    .space_mut(pid)
                    .is_some_and(|space| space.resolve_fault(address, frame.error))
                {
                    crate::security_audit::record(crate::security_audit::Event::UserFault, pid, frame.vector);
                    serial_write("AUNIVRA: USER_FAULT vector=0x");
                    serial_hex(frame.vector);
                    serial_write(" error=0x");
                    serial_hex(frame.error);
                    #[cfg(feature = "diagnostic-addresses")]
                    {
                        serial_write(" ip=0x");
                        serial_hex(frame.rip);
                    }
                    serial_write("\n");
                    scheduler.end_process(pid, ERROR);
                    current = None;
                }
            }
            vector => {
                crate::security_audit::record(crate::security_audit::Event::UserFault, pid, vector);
                serial_write("AUNIVRA: USER_FAULT vector=0x");
                serial_hex(vector);
                serial_write(" error=0x");
                serial_hex(frame.error);
                #[cfg(feature = "diagnostic-addresses")]
                {
                    serial_write(" ip=0x");
                    serial_hex(frame.rip);
                }
                serial_write("\n");
                scheduler.end_process(pid, ERROR);
                current = None;
            }
        }
    }
    RUNNING.store(false, Ordering::Release);
    crate::trace::configure(0);
    drop(scheduler);
    crate::net::retain(|_| false);
    {
        let mut fs = crate::vfs::lock();
        fs.retain_files(|_| false);
        fs.trim();
    }
    crate::heap::drain_quarantine();
    serial_line("AUNIVRA: USER_PROCESS_RETURNED");
    let after = crate::PAGE_ALLOCATOR.lock().allocated_bytes();
    let after_heap = crate::heap::mapped_bytes() as u64;
    // The RAM filesystem may retain kernel heap pages after processes exit.
    if after.checked_sub(after_heap) == baseline.checked_sub(baseline_heap) {
        serial_line("AUNIVRA: USER_MEMORY_RECLAIMED");
    } else {
        serial_write("AUNIVRA: USER_MEMORY_LEAK before=0x");
        serial_hex(baseline);
        serial_write(" after=0x");
        serial_hex(after);
        serial_write("\n");
    }
    restore_interrupts(interrupts);
    true
}
