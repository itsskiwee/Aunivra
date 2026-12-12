//! Timer-preempted user tasks share one kernel stack and one active page table.
use crate::{
    Console,
    files::{File, Storage},
    timer, write_decimal,
};
use aunivra_tiny_abi::{MAX_ARGS, MAX_PATH, PAGE, Result, call, error::*};
use core::{mem::size_of, ptr, slice};

const LEGACY: usize = 0x8000;
const ROOT: usize = 0x9000;
const TABLE: usize = 0xa000;
const TEXT: usize = 0xc000;
const DATA: usize = 0x10000;
const LIMIT: usize = 0x18000;
// Leave one unmapped guard page below the downward-growing stack.
const STACK: usize = 0x19000;
const TOP: usize = 0x1b000;

#[derive(Default)]
#[repr(C)]
struct Frame {
    // pushal, then the processor's privilege-transition frame.
    edi: u32,
    esi: u32,
    ebp: u32,
    ignored: u32,
    ebx: u32,
    edx: u32,
    ecx: u32,
    eax: u32,
    ip: u32,
    cs: u32,
    flags: u32,
    sp: u32,
    ss: u32,
}
const _: () = assert!(size_of::<Frame>() == 52);

unsafe extern "C" {
    fn task_resume(frame: *mut Frame) -> u32;
}

// The loader, syscall validator and page table share the same boundaries.
// Paging is enabled only between task_resume and its matching trap.
struct Space {
    text: Region,
    data: Region,
    stack: Region,
    text_end: usize,
    heap: usize,
    end: usize,
}

fn clear(start: usize, end: usize) {
    unsafe {
        ptr::write_bytes(start as *mut u8, 0, end - start);
    }
}

// One byte per physical page and a task table sized for the smallest ELF
// (one text and two stack pages). Reserve both at the top of usable RAM.
#[derive(Clone, Copy)]
struct Pool {
    end: usize,
    low: usize,
    slots: usize,
    map: usize,
}
static mut POOL: Pool = Pool {
    end: 0,
    low: 0,
    slots: 0,
    map: 0,
};
const FIRST: usize = (TABLE + PAGE) / PAGE;
const HIGH: usize = 0x100000 / PAGE;
type Slot = Option<Task>;

pub fn initialize(end: usize, low: usize) {
    // Standard PC layout. Never use the VGA/ROM hole or PCI aperture.
    let mut top = end.min(0x80000000) / PAGE;
    let low = (low / PAGE).min(160).min(top);
    if top < HIGH + 4 {
        top = low;
    }
    let count = low.saturating_sub(FIRST) + top.saturating_sub(HIGH);
    if count < 4 {
        return;
    }
    let slots = count / 3;
    let bytes = slots * size_of::<Slot>();
    let end = top - (bytes + top).div_ceil(PAGE);
    clear(end * PAGE + bytes, end * PAGE + bytes + end);
    unsafe {
        POOL = Pool {
            end,
            low,
            slots,
            map: end * PAGE + bytes,
        };
    }
}

pub fn report(c: &mut Console) {
    let pool = unsafe { POOL };
    c.write(b"Shared app pages: ");
    write_decimal(
        c,
        (pool.low.min(pool.end).saturating_sub(FIRST) + pool.end.saturating_sub(HIGH)) as u32,
    );
    c.put(b'\n');
}

#[derive(Default)]
struct Region {
    base: usize,
    pages: usize,
}

impl Region {
    fn mark(&self, value: u8) {
        if self.pages != 0 && self.base != LEGACY {
            unsafe {
                ptr::write_bytes((POOL.map + self.base / PAGE) as *mut u8, value, self.pages);
            }
        }
    }

    fn resize(&mut self, preferred: usize, pages: usize) -> Result<()> {
        // Only the scheduler allocates. Temporarily release this region to
        // allow overlapping moves. A failed growth preserves the old mapping.
        let pool = unsafe { POOL };
        self.mark(0);
        let found = core::iter::once(preferred / PAGE)
            .chain(FIRST..pool.low.min(pool.end))
            .chain(HIGH..pool.end)
            .find(|&i| {
                i + pages <= pool.end
                    && (i >= HIGH || i + pages <= pool.low)
                    && (i..i + pages).all(|p| unsafe { *((pool.map + p) as *const u8) == 0 })
            });
        let Some(page) = found else {
            self.mark(1);
            return Err(FULL);
        };
        let base = page * PAGE;
        let keep = self.pages.min(pages) * PAGE;
        if keep != 0 && self.base != base {
            unsafe { ptr::copy(self.base as *const u8, base as *mut u8, keep) };
        }
        for old in (self.base..self.base + self.pages * PAGE).step_by(PAGE) {
            if !(base..base + pages * PAGE).contains(&old) {
                clear(old, old + PAGE);
            }
        }
        clear(base + keep, base + pages * PAGE);
        *self = Self { base, pages };
        self.mark(1);
        Ok(())
    }

    fn map(&self, addr: usize, flags: u32) {
        for i in 0..self.pages {
            unsafe {
                (TABLE as *mut u32)
                    .add(addr / PAGE + i)
                    .write((self.base + i * PAGE) as u32 | flags);
            }
        }
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        for r in [&self.text, &self.data, &self.stack] {
            if r.pages != 0 {
                clear(r.base, r.base + r.pages * PAGE);
                r.mark(0);
            }
        }
    }
}

impl Space {
    fn activate(&self) {
        clear(TABLE + 8 * 4, TABLE + 27 * 4);
        if self.text_end == TEXT {
            self.text.map(LEGACY, 7);
        } else {
            self.text.map(TEXT, 5);
            self.data.map(DATA, 7);
            self.stack.map(STACK, 7);
        }
    }

    #[inline(never)]
    fn load(storage: &mut Storage, file: File, args: &[u8], legacy: bool) -> Result<(Self, Frame)> {
        let mut space = Space {
            text: Region::default(),
            data: Region::default(),
            stack: Region::default(),
            text_end: TEXT,
            heap: DATA,
            end: DATA,
        };
        let mut frame = Frame {
            cs: 0x1b,
            ss: 0x23,
            flags: 0x202,
            ..Frame::default()
        };
        if legacy {
            if !(1..=3840).contains(&file.size) {
                return Err(INVALID);
            }
            space.text = Region {
                base: LEGACY,
                pages: 1,
            };
            clear(LEGACY, LEGACY + PAGE);
            storage.read(file, 0, unsafe {
                slice::from_raw_parts_mut(LEGACY as *mut u8, file.size)
            })?;

            frame.ip = LEGACY as u32;
            frame.sp = (LEGACY + PAGE) as u32;
        } else {
            frame.ip = space.elf(storage, file)?;
            space.stack.resize(STACK, 2)?;
            frame.sp = arguments(args, space.stack.base)?;
        }
        Ok((space, frame))
    }

    // Static little-endian ELF32. A leading RX segment and optional RW
    // segment avoid relocations and leave the rest of the data window free.
    fn elf(&mut self, storage: &mut Storage, file: File) -> Result<u32> {
        let mut header = [0u8; 52 + 2 * 32];
        if file.size < 84 {
            return Err(INVALID);
        }
        let len = file.size.min(header.len());
        storage.read(file, 0, &mut header[..len])?;
        let u16_at = |i: usize| u16::from_le_bytes(header[i..i + 2].try_into().unwrap());
        let u32_at = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap()) as usize;
        let count = u16_at(44) as usize;
        let entry = u32_at(24);
        if &header[..7] != b"\x7fELF\x01\x01\x01"
            || u16_at(16) != 2
            || u16_at(18) != 3
            || u32_at(20) != 1
            || u32_at(28) != 52
            || u16_at(40) != 52
            || u16_at(42) != 32
            || !(1..=2).contains(&count)
        {
            return Err(INVALID);
        }
        let mut min_offset = 52 + count * 32;
        for i in 0..count {
            let p = 52 + 32 * i;
            let offset = u32_at(p + 4);
            let start = u32_at(p + 8);
            let size = u32_at(p + 16);
            let mem = u32_at(p + 20);
            let flags = u32_at(p + 24);
            let align = u32_at(p + 28);
            let (base, limit, access) = if i == 0 {
                (TEXT, DATA, 5)
            } else {
                (DATA, LIMIT, 6)
            };
            if u32_at(p) != 1
                || start != base
                || flags != access
                || size > mem
                || mem == 0
                || mem > limit - base
                || offset < min_offset
                || offset > file.size
                || size > file.size - offset
                || (align > 1 && (!align.is_power_of_two() || start % align != offset % align))
            {
                return Err(INVALID);
            }
            let end = (start + mem).next_multiple_of(PAGE);
            if i == 0 {
                if !(start..start + size).contains(&entry) {
                    return Err(INVALID);
                }
                self.text_end = end;
            } else {
                self.heap = end;
                self.end = end;
            }
            let r = if i == 0 {
                &mut self.text
            } else {
                &mut self.data
            };
            r.resize(start, (end - start) / PAGE)?;
            storage.read(file, offset, unsafe {
                slice::from_raw_parts_mut(r.base as *mut u8, size)
            })?;
            min_offset = offset + size;
        }
        Ok(entry as u32)
    }

    fn resize(&mut self, pages: usize) -> Result<usize> {
        if pages > (LIMIT - self.heap) / PAGE {
            return Err(FULL);
        }
        let new = self.heap + pages * PAGE;
        self.data.resize(DATA, (new - DATA) / PAGE)?;
        self.end = new;
        Ok(self.heap)
    }

    fn translate(&self, start: usize, len: usize, write: bool) -> Result<usize> {
        let end = start.checked_add(len).ok_or(POINTER)?;
        if start >= STACK && end <= TOP {
            Ok(self.stack.base + (start - STACK))
        } else if start >= DATA && end <= self.end {
            Ok(self.data.base + (start - DATA))
        } else if !write && start >= TEXT && end <= self.text_end {
            Ok(self.text.base + (start - TEXT))
        } else {
            Err(POINTER)
        }
    }

    fn input(&self, start: usize, len: usize) -> Result<&[u8]> {
        if len == 0 {
            return Ok(&[]);
        }
        let start = self.translate(start, len, false)?;
        Ok(unsafe { slice::from_raw_parts(start as *const u8, len) })
    }

    fn output(&mut self, start: usize, len: usize) -> Result<&mut [u8]> {
        if len == 0 {
            return Ok(&mut []);
        }
        let start = self.translate(start, len, true)?;
        Ok(unsafe { slice::from_raw_parts_mut(start as *mut u8, len) })
    }
}

// cdecl entry with a null return address, argc, argv and a null argv sentinel.
// The top 260 bytes hold all 12 pointers and the command line (at most 96 B).
fn arguments(line: &[u8], base: usize) -> Result<u32> {
    let sp = TOP - 260;
    let block = unsafe { slice::from_raw_parts_mut((base + (sp - STACK)) as *mut u8, 260) };
    let mut count = 0usize;
    let mut pos = 80;
    for arg in line.split(|&b| b == b' ').filter(|arg| !arg.is_empty()) {
        if count == MAX_ARGS || pos + arg.len() >= block.len() {
            return Err(TOO_BIG);
        }
        let slot = 12 + count * 4;
        block[slot..slot + 4].copy_from_slice(&((sp + pos) as u32).to_le_bytes());
        block[pos..pos + arg.len()].copy_from_slice(arg);
        count += 1;
        pos += arg.len() + 1;
    }
    block[4..8].copy_from_slice(&(count as u32).to_le_bytes());
    block[8..12].copy_from_slice(&((sp + 12) as u32).to_le_bytes());
    Ok(sp as u32)
}

fn syscall(f: &Frame, space: &mut Space, c: &mut Console, fs: &mut Storage) -> Result<usize> {
    let (a, b, ptr, len) = (
        f.ecx as usize,
        f.edx as usize,
        f.edi as usize,
        f.ebx as usize,
    );
    match f.eax {
        call::WRITE => {
            if b > PAGE {
                return Err(TOO_BIG);
            }
            let bytes = space.input(a, b)?;
            for &byte in bytes {
                if byte == 12 {
                    c.clear();
                } else if byte == 8 {
                    c.backspace();
                } else {
                    c.text(&[byte]);
                }
            }
            Ok(b)
        }
        call::TICKS => Ok(timer::ticks() as usize),
        call::PAGES => space.resize(a),
        call::READ | call::LIST | call::SAVE | call::REMOVE => {
            // Copy the name first. The output buffer may overlap its address.
            if b > MAX_PATH {
                return Err(INVALID);
            }
            let mut path = [0; MAX_PATH];
            path[..b].copy_from_slice(space.input(a, b)?);
            let path = &path[..b];
            match f.eax {
                call::READ => {
                    let file = fs.open(path)?;
                    if file.size > len {
                        return Err(TOO_BIG);
                    }
                    fs.read(file, 0, space.output(ptr, file.size)?)?;
                    Ok(file.size)
                }
                call::LIST => {
                    let out = space.output(ptr, len)?;
                    let mut n = 0;
                    fs.list(path, &mut |name| {
                        if n + name.len() < out.len() {
                            out[n..n + name.len()].copy_from_slice(name);
                            out[n + name.len()] = b'\n';
                        }
                        n += name.len() + 1;
                    })?;
                    if n > len {
                        return Err(TOO_BIG);
                    }
                    Ok(n)
                }
                call::SAVE => {
                    fs.change(path, Some(space.input(ptr, len)?))?;
                    Ok(len)
                }
                _ => {
                    fs.change(path, None)?;
                    Ok(0)
                }
            }
        }
        _ => Err(UNKNOWN),
    }
}

fn replacement(f: &Frame, space: &Space, fs: &mut Storage, command: &mut [u8]) -> Result<usize> {
    let n = f.edx as usize;
    if n > command.len() {
        return Err(TOO_BIG);
    }
    let bytes = space.input(f.ecx as usize, n)?;
    let (name, _) = crate::split(bytes);
    if !name.ends_with(b".elf") || !bytes.iter().all(|b| (b' '..=b'~').contains(b)) {
        return Err(INVALID);
    }
    fs.open(name)?;
    command[..n].copy_from_slice(bytes);
    Ok(n)
}

#[derive(Clone, Copy)]
enum State {
    Ready,
    Sleep(u32),
    Reading,
    Writing(usize),
}

struct Task {
    frame: Frame,
    space: Space,
    state: State,
    key: Option<u8>,
}

// The privilege transition must land in a supervisor-mapped page even
// when the task record itself lives above the active virtual address space.
#[inline(never)]
fn resume(task: &mut Task) -> u32 {
    let mut saved = core::mem::take(&mut task.frame);
    let trap = unsafe { task_resume(&mut saved) };
    task.frame = saved;
    trap
}

#[inline(never)]
fn launch(slot: &mut Option<Task>, fs: &mut Storage, args: &[u8]) -> Result<()> {
    let (program, tail) = crate::split(args);
    let legacy = program.ends_with(b".bin");
    if legacy && !tail.is_empty() || !legacy && !program.ends_with(b".elf") {
        return Err(INVALID);
    }
    let file = fs.open(program)?;
    let (space, frame) = Space::load(fs, file, args, legacy)?;
    *slot = Some(Task {
        frame,
        space,
        state: State::Ready,
        key: None,
    });
    Ok(())
}

// Slot zero owns the terminal. Its children have one input byte and
// backpressure on output: the child's buffer remains live until drained.
fn control(parent: &mut Task, children: &mut [Option<Task>], fs: &mut Storage) -> Result<usize> {
    let f = &parent.frame;
    if f.eax == call::SPAWN {
        let i = children.iter().position(Option::is_none).ok_or(FULL)?;
        let mut line = [0; crate::LINE_CAPACITY];
        let len = replacement(f, &parent.space, fs, &mut line)?;
        launch(&mut children[i], fs, &line[..len])?;
        return Ok(i + 1);
    }
    if f.ecx == 0 {
        return Err(INVALID);
    }
    let slot = children.get_mut(f.ecx as usize - 1).ok_or(MISSING)?;
    let child = slot.as_mut().ok_or(MISSING)?;
    match f.eax {
        call::CLOSE => *slot = None,
        call::SEND => {
            if f.edx == 0 || f.edx > 255 {
                return Err(INVALID);
            }
            if child.key.is_some() {
                return Err(FULL);
            }
            child.key = Some(f.edx as u8);
        }
        _ => {
            if let State::Writing(pos) = child.state {
                let size = child.frame.edx as usize;
                let n = (size - pos).min(f.ebx as usize);
                let bytes = child.space.input(child.frame.ecx as usize, size)?;
                parent
                    .space
                    .output(f.edi as usize, n)?
                    .copy_from_slice(&bytes[pos..pos + n]);
                child.state = if pos + n == size {
                    State::Ready
                } else {
                    State::Writing(pos + n)
                };
                return Ok(n);
            }
        }
    }
    Ok(0)
}

struct Tasks {
    records: *mut Slot,
    initialized: usize,
    capacity: usize,
}

impl Tasks {
    fn prefix(&mut self, count: usize) -> &mut [Slot] {
        let n = count.min(self.capacity);
        // Only this scheduler owns the reserved table. Never borrow an
        // uninitialized Option, even on hardware with nonzero initial RAM.
        unsafe {
            while self.initialized < n {
                self.records.add(self.initialized).write(None);
                self.initialized += 1;
            }
            slice::from_raw_parts_mut(self.records, n)
        }
    }
}

fn schedule(table: &mut Tasks, c: &mut Console, fs: &mut Storage) -> Result<()> {
    let mut sampled = timer::ticks();
    let mut next = 0;
    let mut span = 1;
    loop {
        // Keep one spare slot for spawning. Visits scale with the active set.
        let jobs = table.prefix(span + 1);
        if jobs[0].is_none() {
            break;
        }
        let now = timer::ticks();
        if now != sampled {
            sampled = now;
            if c.interrupted() {
                break;
            }
            #[cfg(feature = "network-ne2000")]
            c.network.poll();
        }
        let mut ran = false;
        while span > 1 && jobs[span - 1].is_none() {
            span -= 1;
        }
        if next >= span {
            next = 0;
        }
        let round = span;
        for _ in 0..round {
            let i = next;
            next = (next + 1) % round;
            let Some(task) = &mut jobs[i] else { continue };
            match task.state {
                State::Writing(_) => continue,
                State::Sleep(until) if (now.wrapping_sub(until) as i32) < 0 => continue,
                State::Reading => {
                    let key = if i == 0 { c.queued() } else { task.key.take() };
                    let Some(key) = key else { continue };
                    task.frame.eax = key as u32;
                }
                _ => {}
            }
            ran = true;
            task.state = State::Ready;
            task.space.activate();
            let trap = resume(task);
            let f = &mut task.frame;
            if trap == 1 {
                break;
            }
            if trap >= 0x100 {
                c.write(b"program fault vector ");
                write_decimal(c, trap - 0x100);
                c.put(b'\n');
                jobs[i] = None;
                break;
            }
            if task.space.text_end == TEXT {
                let offset = (f.eax as usize).wrapping_sub(LEGACY);
                let length = f.edx as usize;
                if length > 256 || (length != 0 && offset > PAGE - length) {
                    c.write(b"invalid program output\n");
                } else if length != 0 {
                    c.text(unsafe { slice::from_raw_parts(f.eax as *const u8, length) });
                    c.put(b'\n');
                }
                return Ok(());
            }
            let result = match f.eax {
                call::EXIT => {
                    if i == 0 && f.ecx != 0 {
                        c.write(b"exit status ");
                        write_decimal(c, f.ecx & 255);
                        c.put(b'\n');
                    }
                    jobs[i] = None;
                    break;
                }
                call::EXEC => {
                    let mut line = [0; crate::LINE_CAPACITY];
                    match replacement(f, &task.space, fs, &mut line) {
                        Ok(n) => {
                            jobs[i] = None;
                            let result = launch(&mut jobs[i], fs, &line[..n]);
                            if i == 0 {
                                result?;
                            }
                            break;
                        }
                        Err(e) => Err(e),
                    }
                }
                call::SLEEP => {
                    if f.ecx > i32::MAX as u32 {
                        Err(INVALID)
                    } else {
                        task.state = State::Sleep(timer::ticks().wrapping_add(f.ecx));
                        Ok(0)
                    }
                }
                call::KEY => {
                    let key = if i == 0 {
                        if c.key_count == 0 && c.interrupted() {
                            return Ok(());
                        }
                        c.queued()
                    } else {
                        task.key.take()
                    };
                    if key.is_none() && f.ecx != 0 {
                        task.state = State::Reading;
                    }
                    Ok(key.unwrap_or(0) as usize)
                }
                call::WRITE if i != 0 => {
                    let n = f.edx as usize;
                    if n > PAGE {
                        Err(TOO_BIG)
                    } else if n == 0 {
                        Ok(0)
                    } else {
                        task.space.input(f.ecx as usize, n).map(|_| {
                            task.state = State::Writing(0);
                            n
                        })
                    }
                }
                call::SPAWN..=call::CLOSE if i == 0 => {
                    let spawning = f.eax == call::SPAWN;
                    let (root, children) = jobs.split_first_mut().unwrap();
                    let result = control(root.as_mut().unwrap(), children, fs);
                    if spawning && let Ok(id) = result {
                        span = span.max(id + 1);
                    }
                    result
                }
                _ => syscall(f, &mut task.space, c, fs),
            };
            jobs[i].as_mut().unwrap().frame.eax = result.unwrap_or_else(|e| e as usize) as u32;
            break;
        }
        if !ran {
            c.idle();
        }
    }
    Ok(())
}

pub fn run(c: &mut Console, fs: &mut Storage, args: &[u8]) -> Result<()> {
    let pool = unsafe { POOL };
    if pool.slots == 0 {
        return Err(FULL);
    }
    let mut table = Tasks {
        records: (pool.end * PAGE) as *mut Slot,
        initialized: 0,
        capacity: pool.slots,
    };
    clear(ROOT, TABLE + PAGE);
    unsafe {
        (ROOT as *mut u32).write(TABLE as u32 | 7);
    }
    Region {
        base: PAGE,
        pages: 7,
    }
    .map(PAGE, 3);
    let result =
        launch(&mut table.prefix(1)[0], fs, args).and_then(|_| schedule(&mut table, c, fs));
    for job in table.prefix(table.initialized) {
        *job = None;
    }
    clear(ROOT, TABLE + PAGE);
    clear(
        pool.end * PAGE,
        pool.end * PAGE + table.initialized * size_of::<Slot>(),
    );
    result
}
