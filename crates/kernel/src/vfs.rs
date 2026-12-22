//! A small in-memory filesystem. File descriptions survive unlink and share
//! their offsets across descriptor duplication and fork.
use crate::sync::SpinLock;
use alloc::{
    alloc::{alloc, dealloc, Layout},
    vec::Vec,
};
use core::{
    ops::Deref,
    ptr::{self, NonNull},
    sync::atomic::{fence, AtomicUsize, Ordering},
};

const MAX_PATH: usize = 255;
const MAX_FILE: usize = 64 << 20;
const MAX_EXECUTABLE_BYTES: usize = 64 << 10;
const MAX_NODES: usize = 1024;
const MAX_OPEN_FILES: usize = 4096;
const MAX_LINKED_BYTES: usize = 64 << 20;
const SNAPSHOT_V2: &[u8; 8] = b"AVFSv2\0\0";
const SNAPSHOT_V3: &[u8; 8] = b"AVFSv3\0\0";

#[derive(Clone, Copy)]
pub struct Credentials {
    pub uid: u64,
    pub gid: u64,
}

fn timestamp() -> u64 { crate::rtc::unix_ns().unwrap_or(0) }
pub const READ: u64 = 1;
pub const WRITE: u64 = 2;
pub const CREATE: u64 = 4;
pub const TRUNCATE: u64 = 8;
pub const EXCLUSIVE: u64 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Path {
    bytes: [u8; MAX_PATH],
    len: usize,
}

impl Path {
    fn parse(input: &[u8]) -> Option<Self> {
        if input.first() != Some(&b'/') || input.len() > MAX_PATH {
            return None;
        }
        let mut path = Self {
            bytes: [0; MAX_PATH],
            len: 1,
        };
        path.bytes[0] = b'/';
        for part in input.split(|&b| b == b'/') {
            if part.is_empty() || part == b"." {
                continue;
            }
            if part == b".." {
                path = path.parent().unwrap_or(path);
                continue;
            }
            if part.len() > 63 || part.iter().any(|&b| b < 32 || b >= 127) {
                return None;
            }
            let separator = usize::from(path.len != 1);
            if path.len + separator + part.len() > MAX_PATH {
                return None;
            }
            if separator != 0 {
                path.bytes[path.len] = b'/';
                path.len += 1;
            }
            path.bytes[path.len..path.len + part.len()].copy_from_slice(part);
            path.len += part.len();
        }
        Some(path)
    }

    fn parent(self) -> Option<Self> {
        if self.len == 1 {
            return None;
        }
        let mut result = self;
        result.len = self.bytes[..self.len]
            .iter()
            .rposition(|&b| b == b'/')?
            .max(1);
        result.bytes[result.len..].fill(0);
        Some(result)
    }

    fn name(&self) -> &[u8] {
        let start = self.bytes[..self.len]
            .iter()
            .rposition(|&b| b == b'/')
            .unwrap_or(0)
            + 1;
        &self.bytes[start..self.len]
    }
}

struct Node {
    id: u64,
    path: Option<Path>,
    directory: bool,
    owner: u64,
    group: u64,
    mode: u16,
    data: FileBytes,
    // Creation, modification, access and metadata-change times in Unix ns.
    times: [u64; 4],
}

struct FileStorage {
    references: AtomicUsize,
    bytes: Vec<u8>,
}

/// Immutable file versions may be pinned by private memory mappings.
pub struct FileBytes(NonNull<FileStorage>);

// SAFETY: the allocation owns a Send Vec. Shared versions are immutable, and
// their atomic reference count keeps the allocation alive across threads.
unsafe impl Send for FileBytes {}
// SAFETY: mutation requires a unique handle. A shared version is copied first.
unsafe impl Sync for FileBytes {}

impl FileBytes {
    /// Stable identity for this immutable version while a handle remains alive.
    pub fn identity(&self) -> usize {
        self.0.as_ptr() as usize
    }

    fn from_bytes(bytes: Vec<u8>) -> Option<Self> {
        let pointer = NonNull::new(unsafe { alloc(Layout::new::<FileStorage>()) }.cast::<FileStorage>())?;
        unsafe { pointer.as_ptr().write(FileStorage { references: AtomicUsize::new(1), bytes }) };
        Some(Self(pointer))
    }

    fn unique(&mut self) -> Option<&mut Vec<u8>> {
        if unsafe { self.0.as_ref() }.references.load(Ordering::Acquire) != 1 {
            let mut copy = Vec::new();
            copy.try_reserve_exact(self.len()).ok()?;
            copy.extend_from_slice(self);
            *self = Self::from_bytes(copy)?;
        }
        Some(&mut unsafe { self.0.as_mut() }.bytes)
    }
}

impl Deref for FileBytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &unsafe { self.0.as_ref() }.bytes }
}

impl Clone for FileBytes {
    fn clone(&self) -> Self {
        unsafe { self.0.as_ref() }.references.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n > 0 && n < usize::MAX / 2).then(|| n + 1)
        }).expect("invalid file reference count");
        Self(self.0)
    }
}

impl Drop for FileBytes {
    fn drop(&mut self) {
        let old = unsafe { self.0.as_ref() }.references.try_update(Ordering::Release, Ordering::Relaxed, |n| n.checked_sub(1))
            .expect("file reference underflow");
        if old == 1 {
            fence(Ordering::Acquire);
            unsafe {
                ptr::drop_in_place(self.0.as_ptr());
                dealloc(self.0.as_ptr().cast(), Layout::new::<FileStorage>());
            }
        }
    }
}

struct OpenFile {
    id: u64,
    node: u64,
    offset: usize,
    flags: u64,
}

pub struct Vfs {
    nodes: Vec<Node>,
    files: Vec<OpenFile>,
    next: u64,
}

static VFS: SpinLock<Vfs> = SpinLock::new(Vfs {
    nodes: Vec::new(),
    files: Vec::new(),
    next: 1,
});

pub fn lock() -> crate::sync::Guard<'static, Vfs> {
    VFS.lock()
}

pub fn initialize() -> bool {
    let mut fs = lock();
    if !fs.nodes.is_empty() {
        return true;
    }
    if fs.nodes.try_reserve_exact(2).is_err() {
        return false;
    }
    for (name, mode) in [(b"/".as_slice(), 0o755), (b"/tmp".as_slice(), 0o777)] {
        let path = Path::parse(name).unwrap();
        if fs.insert(path, true, 0, 0, mode).is_none() {
            return false;
        }
    }
    true
}

impl Vfs {
    /// Serialize the linked entries in the persistent mount. Open unlinked
    /// files are deliberately excluded from the on-disk image.
    pub fn data_snapshot(&self, limit: usize) -> Option<Vec<u8>> {
        let mut output = Vec::new();
        if limit < SNAPSHOT_V3.len() { return None; }
        output.try_reserve(SNAPSHOT_V3.len()).ok()?;
        output.extend_from_slice(SNAPSHOT_V3);
        for node in &self.nodes {
            let Some(path) = node.path else {
                continue;
            };
            let name = &path.bytes[..path.len];
            if name != b"/data" && !name.starts_with(b"/data/") {
                continue;
            }
            let size = 49usize
                .checked_add(name.len())?
                .checked_add(node.data.len())?;
            if output.len().checked_add(size)? > limit || node.owner > u32::MAX as u64 || node.group > u32::MAX as u64 {
                return None;
            }
            output.try_reserve(size).ok()?;
            output.extend_from_slice(&(name.len() as u16).to_le_bytes());
            output.extend_from_slice(&node.mode.to_le_bytes());
            output.extend_from_slice(&(node.owner as u32).to_le_bytes());
            output.push(u8::from(node.directory));
            output.extend_from_slice(&(node.data.len() as u32).to_le_bytes());
            output.extend_from_slice(&(node.group as u32).to_le_bytes());
            for time in node.times { output.extend_from_slice(&time.to_le_bytes()); }
            output.extend_from_slice(name);
            output.extend_from_slice(&node.data);
        }
        Some(output)
    }

    /// Install a verified snapshot atomically. Parent directories must precede
    /// their children and paths must already be canonical.
    pub fn mount_data(&mut self, bytes: &[u8]) -> Option<()> {
        let original = self.nodes.len();
        let result = (|| {
            if bytes.is_empty() {
                self.insert(Path::parse(b"/data")?, true, 0, 0, 0o777)?;
                return Some(());
            }
            let version3 = bytes.starts_with(SNAPSHOT_V3);
            let version2 = version3 || bytes.starts_with(SNAPSHOT_V2);
            let mut at = if version2 { SNAPSHOT_V2.len() } else { 0 };
            let mut root = false;
            while at < bytes.len() {
                let header = bytes.get(at..at.checked_add(13)?)?;
                let length = u16::from_le_bytes(header[0..2].try_into().ok()?) as usize;
                let mode = u16::from_le_bytes(header[2..4].try_into().ok()?);
                let owner = u32::from_le_bytes(header[4..8].try_into().ok()?) as u64;
                let directory = match header[8] {
                    0 => false,
                    1 => true,
                    _ => return None,
                };
                let size = u32::from_le_bytes(header[9..13].try_into().ok()?) as usize;
                if mode > 0o777 || size > MAX_FILE || directory && size != 0 {
                    return None;
                }
                at += 13;
                let group = if version3 {
                    let raw = bytes.get(at..at.checked_add(4)?)?;
                    at += 4;
                    u32::from_le_bytes(raw.try_into().ok()?) as u64
                } else { owner };
                let mut times = [0; 4];
                if version2 {
                    let raw = bytes.get(at..at.checked_add(32)?)?;
                    for (time, data) in times.iter_mut().zip(raw.chunks_exact(8)) {
                        *time = u64::from_le_bytes(data.try_into().ok()?);
                    }
                    at += 32;
                }
                let name = bytes.get(at..at.checked_add(length)?)?;
                at += length;
                let data = bytes.get(at..at.checked_add(size)?)?;
                at += size;
                let path = Path::parse(name)?;
                if &path.bytes[..path.len] != name
                    || (name != b"/data" && !name.starts_with(b"/data/"))
                    || self.find(path).is_some()
                {
                    return None;
                }
                if name == b"/data" {
                    if root || !directory {
                        return None;
                    }
                    root = true;
                } else {
                    let parent = self.find(path.parent()?)?;
                    if !self.nodes[parent].directory {
                        return None;
                    }
                }
                let i = self.insert(path, directory, owner, group, mode)?;
                self.nodes[i].times = times;
                let contents = self.nodes[i].data.unique()?;
                contents.try_reserve_exact(size).ok()?;
                contents.extend_from_slice(data);
            }
            root.then_some(())
        })();
        if result.is_none() {
            self.nodes.truncate(original);
        }
        result
    }

    fn id(&mut self) -> Option<u64> {
        let id = self.next;
        self.next = self.next.checked_add(1)?;
        Some(id)
    }

    fn find(&self, path: Path) -> Option<usize> {
        self.nodes.iter().position(|n| n.path == Some(path))
    }
    fn allowed(node: &Node, credentials: Credentials, bits: u16) -> bool {
        let shift = if credentials.uid == node.owner { 6 }
            else if credentials.gid == node.group { 3 } else { 0 };
        credentials.uid == 0 || ((node.mode >> shift) & bits) == bits
    }

    fn traverse(&self, path: Path, uid: Credentials) -> Option<()> {
        let mut parent = path.parent();
        while let Some(p) = parent {
            let node = &self.nodes[self.find(p)?];
            if !node.directory || !Self::allowed(node, uid, 1) {
                return None;
            }
            parent = p.parent();
        }
        Some(())
    }

    // Check each original directory before normalizing dot components.
    fn resolve(&self, name: &[u8], uid: Credentials) -> Option<Path> {
        let path = Path::parse(name)?;
        for (index, &byte) in name.iter().enumerate().skip(1) {
            if byte != b'/' {
                continue;
            }
            let prefix = Path::parse(&name[..index])?;
            let dir = &self.nodes[self.find(prefix)?];
            if !dir.directory || !Self::allowed(dir, uid, 1) {
                return None;
            }
        }
        self.traverse(path, uid)?;
        Some(path)
    }

    fn writable_parent(&self, path: Path, uid: Credentials) -> Option<()> {
        self.traverse(path, uid)?;
        let node = &self.nodes[self.find(path.parent()?)?];
        (node.directory && Self::allowed(node, uid, 3)).then_some(())
    }

    fn insert(&mut self, path: Path, directory: bool, owner: u64, group: u64, mode: u16) -> Option<usize> {
        if self.nodes.len() >= MAX_NODES { return None; }
        self.nodes.try_reserve(1).ok()?;
        let id = self.id()?;
        let now = timestamp();
        self.nodes.push(Node {
            id,
            path: Some(path),
            directory,
            owner,
            group,
            mode: mode & 0o777,
            data: FileBytes::from_bytes(Vec::new())?,
            times: [now; 4],
        });
        Some(self.nodes.len() - 1)
    }

    fn touch_parent(&mut self, path: Path) {
        if let Some(i) = path.parent().and_then(|p| self.find(p)) {
            let now = timestamp();
            self.nodes[i].times[1] = now;
            self.nodes[i].times[3] = now;
        }
    }

    pub fn open(&mut self, name: &[u8], uid: Credentials, flags: u64, mode: u64) -> Option<u64> {
        if self.files.len() >= MAX_OPEN_FILES || flags & !31 != 0
            || flags & (READ | WRITE) == 0
            || flags & TRUNCATE != 0 && flags & WRITE == 0
            || flags & EXCLUSIVE != 0 && flags & CREATE == 0
            || mode > 0o777
        {
            return None;
        }
        let path = self.resolve(name, uid)?;
        self.traverse(path, uid)?;
        self.files.try_reserve(1).ok()?;
        let handle = self.id()?;
        let exists = self.find(path);
        let index = match exists {
            Some(_) if flags & CREATE != 0 && flags & EXCLUSIVE != 0 => return None,
            Some(i) => i,
            None if flags & CREATE != 0 => {
                self.writable_parent(path, uid)?;
                self.insert(path, false, uid.uid, uid.gid, mode as u16)?
            }
            None => return None,
        };
        if exists.is_none() { self.touch_parent(path); }
        let node = &mut self.nodes[index];
        if node.directory
            || exists.is_some()
                && (flags & READ != 0 && !Self::allowed(node, uid, 4)
                    || flags & WRITE != 0 && !Self::allowed(node, uid, 2))
        {
            return None;
        }
        if flags & TRUNCATE != 0 {
            node.data = FileBytes::from_bytes(Vec::new())?;
            let now = timestamp();
            node.times[1] = now;
            node.times[3] = now;
        }
        self.files.push(OpenFile {
            id: handle,
            node: node.id,
            offset: 0,
            flags,
        });
        Some(handle)
    }

    pub fn mkdir(&mut self, name: &[u8], uid: Credentials, mode: u64) -> Option<()> {
        if mode > 0o777 {
            return None;
        }
        let path = self.resolve(name, uid)?;
        if self.find(path).is_some() {
            return None;
        }
        self.writable_parent(path, uid)?;
        self.insert(path, true, uid.uid, uid.gid, mode as u16)?;
        self.touch_parent(path);
        Some(())
    }

    pub fn remove(&mut self, name: &[u8], uid: Credentials, directory: bool) -> Option<()> {
        let path = self.resolve(name, uid)?;
        if matches!(&path.bytes[..path.len], b"/data" | b"/tmp") {
            return None;
        }
        self.writable_parent(path, uid)?;
        let i = self.find(path)?;
        if self.nodes[i].directory != directory
            || directory
                && self
                    .nodes
                    .iter()
                    .any(|n| n.path.is_some_and(|p| p.parent() == Some(path)))
        {
            return None;
        }
        self.nodes[i].path = None;
        self.touch_parent(path);
        self.collect();
        Some(())
    }

    pub fn chmod(&mut self, name: &[u8], uid: Credentials, mode: u64) -> Option<()> {
        if mode > 0o777 {
            return None;
        }
        let path = self.resolve(name, uid)?;
        self.traverse(path, uid)?;
        let i = self.find(path)?;
        if uid.uid != 0 && self.nodes[i].owner != uid.uid {
            return None;
        }
        self.nodes[i].mode = mode as u16;
        self.nodes[i].times[3] = timestamp();
        Some(())
    }

    /// Size, mode, kind (1 file, 2 directory), and owner.
    pub fn stat(&self, name: &[u8], uid: Credentials) -> Option<[u64; 4]> {
        let path = self.resolve(name, uid)?;
        self.traverse(path, uid)?;
        let n = &self.nodes[self.find(path)?];
        Some([
            n.data.len() as u64,
            n.mode as u64,
            if n.directory { 2 } else { 1 },
            n.owner,
        ])
    }

    /// Capacity of the shared RAM-backed VFS pool, including open unlinked files.
    pub fn capacity(&self, name: &[u8], uid: Credentials) -> Option<[u64; 4]> {
        let path = self.resolve(name, uid)?;
        self.find(path)?;
        let used = self.nodes.iter().try_fold(0usize, |n, node| n.checked_add(node.data.len()))?;
        Some([MAX_LINKED_BYTES as u64, used as u64, MAX_NODES as u64, self.nodes.len() as u64])
    }

    /// Check in-memory node, path and open-description invariants.
    pub fn consistent(&self) -> bool {
        if self.nodes.len() > MAX_NODES || self.files.len() > MAX_OPEN_FILES
            || !Path::parse(b"/").and_then(|p| self.find(p)).is_some_and(|i| self.nodes[i].directory)
        { return false; }
        let mut bytes = 0usize;
        for (i, node) in self.nodes.iter().enumerate() {
            if node.id == 0 || node.id >= self.next || node.mode > 0o777
                || node.data.len() > MAX_FILE || node.directory && !node.data.is_empty()
                || self.nodes[..i].iter().any(|n| n.id == node.id)
            { return false; }
            let Some(total) = bytes.checked_add(node.data.len()) else { return false; };
            bytes = total;
            if let Some(path) = node.path {
                if path.len == 0 || path.len > MAX_PATH || Path::parse(&path.bytes[..path.len]) != Some(path)
                    || self.nodes[..i].iter().any(|n| n.path == Some(path))
                { return false; }
                if let Some(parent) = path.parent()
                    && !self.find(parent).is_some_and(|p| self.nodes[p].directory) { return false; }
            } else if !self.files.iter().any(|f| f.node == node.id) { return false; }
        }
        bytes <= MAX_LINKED_BYTES && self.files.iter().enumerate().all(|(i, file)| {
            file.id != 0 && file.id < self.next && file.offset <= MAX_FILE
                && file.flags & !31 == 0 && file.flags & (READ | WRITE) != 0
                && !self.files[..i].iter().any(|f| f.id == file.id)
                && self.nodes.iter().any(|n| n.id == file.node && !n.directory)
        })
    }

    /// Pin the exact file version authorized for execution under this lock.
    pub fn executable(&self, name: &[u8], uid: Credentials) -> Option<FileBytes> {
        let path = self.resolve(name, uid)?;
        let node = &self.nodes[self.find(path)?];
        if node.directory || node.mode & 0o111 == 0 || !Self::allowed(node, uid, 1)
            || node.data.len() > MAX_EXECUTABLE_BYTES
        {
            return None;
        }
        Some(node.data.clone())
    }

    pub fn stat_times(&self, name: &[u8], uid: Credentials) -> Option<[u64; 4]> {
        let path = self.resolve(name, uid)?;
        Some(self.nodes[self.find(path)?].times)
    }

    pub fn list(&self, name: &[u8], uid: Credentials, output: &mut [u8]) -> Option<usize> {
        let path = self.resolve(name, uid)?;
        self.traverse(path, uid)?;
        let dir = &self.nodes[self.find(path)?];
        if !dir.directory || !Self::allowed(dir, uid, 5) {
            return None;
        }
        let mut used = 0;
        for node in &self.nodes {
            let Some(child) = node.path.filter(|p| p.parent() == Some(path)) else {
                continue;
            };
            let name = child.name();
            let end = used + name.len() + usize::from(node.directory) + 1;
            if end > output.len() {
                return None;
            }
            output[used..used + name.len()].copy_from_slice(name);
            used += name.len();
            if node.directory {
                output[used] = b'/';
                used += 1;
            }
            output[used] = b'\n';
            used += 1;
        }
        Some(used)
    }

    pub fn group(&self, name: &[u8], credentials: Credentials) -> Option<u64> {
        let path = self.resolve(name, credentials)?;
        Some(self.nodes[self.find(path)?].group)
    }

    pub fn set_group(&mut self, name: &[u8], credentials: Credentials, group: u64) -> Option<()> {
        if credentials.uid != 0 || group > u32::MAX as u64 { return None; }
        let path = self.resolve(name, credentials)?;
        let index = self.find(path)?;
        self.nodes[index].group = group;
        self.nodes[index].times[3] = timestamp();
        Some(())
    }

    fn indices(&self, handle: u64) -> Option<(usize, usize)> {
        let f = self.files.iter().position(|f| f.id == handle)?;
        let n = self.nodes.iter().position(|n| n.id == self.files[f].node)?;
        Some((f, n))
    }

    pub fn descriptor_access(&self, handle: u64) -> Option<u64> {
        let (file, _) = self.indices(handle)?;
        Some(self.files[file].flags & (READ | WRITE))
    }

    /// Pin the readable version without changing the file description offset.
    pub fn map_snapshot(&self, handle: u64) -> Option<FileBytes> {
        let (file, node) = self.indices(handle)?;
        (self.files[file].flags & READ != 0 && !self.nodes[node].directory)
            .then(|| self.nodes[node].data.clone())
    }

    pub fn peek(&self, handle: u64, output: &mut [u8]) -> Option<usize> {
        let (f, n) = self.indices(handle)?;
        let file = &self.files[f];
        if file.flags & READ == 0 {
            return None;
        }
        let data = &self.nodes[n].data;
        let start = file.offset.min(data.len());
        let count = output.len().min(data.len() - start);
        output[..count].copy_from_slice(&data[start..start + count]);
        Some(count)
    }

    pub fn advance(&mut self, handle: u64, count: usize) -> Option<()> {
        let (f, n) = self.indices(handle)?;
        self.files[f].offset = self.files[f].offset.checked_add(count)?;
        if count != 0 { self.nodes[n].times[2] = timestamp(); }
        Some(())
    }

    pub fn write(&mut self, handle: u64, bytes: &[u8]) -> Option<usize> {
        let (f, n) = self.indices(handle)?;
        if self.files[f].flags & WRITE == 0 {
            return None;
        }
        let start = self.files[f].offset;
        let end = start
            .checked_add(bytes.len())
            .filter(|&end| end <= MAX_FILE)?;
        let growth = end.saturating_sub(self.nodes[n].data.len());
        if growth != 0 {
            let used = self.nodes.iter().try_fold(0usize, |total, node| total.checked_add(node.data.len()))?;
            if used.checked_add(growth)? > MAX_LINKED_BYTES { return None; }
        }
        let data = self.nodes[n].data.unique()?;
        if end > data.len() {
            data.try_reserve(end - data.len()).ok()?;
            data.resize(end, 0);
        }
        data[start..end].copy_from_slice(bytes);
        if !bytes.is_empty() {
            let now = timestamp();
            self.nodes[n].times[1] = now;
            self.nodes[n].times[3] = now;
        }
        self.files[f].offset = end;
        Some(bytes.len())
    }

    pub fn seek(&mut self, handle: u64, offset: i64, whence: u64) -> Option<u64> {
        let (f, n) = self.indices(handle)?;
        let base = match whence {
            0 => 0,
            1 => self.files[f].offset,
            2 => self.nodes[n].data.len(),
            _ => return None,
        };
        let position = base as i128 + i128::from(offset);
        if !(0..=MAX_FILE as i128).contains(&position) {
            return None;
        }
        self.files[f].offset = position as usize;
        Some(position as u64)
    }

    pub fn retain_files(&mut self, mut live: impl FnMut(u64) -> bool) {
        self.files.retain(|f| live(f.id));
        self.collect();
    }

    fn collect(&mut self) {
        self.nodes
            .retain(|n| n.path.is_some() || self.files.iter().any(|f| f.node == n.id));
    }

    pub fn trim(&mut self) {
        self.nodes.shrink_to_fit();
        self.files.shrink_to_fit();
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    fn empty() -> Vfs {
        let mut fs = Vfs { nodes: Vec::new(), files: Vec::new(), next: 1 };
        fs.insert(Path::parse(b"/").unwrap(), true, 0, 0, 0o755).unwrap();
        fs
    }

    #[test]
    fn capacity_and_consistency_include_open_unlinked_files() {
        let mut fs = empty();
        let root = Credentials { uid: 0, gid: 0 };
        fs.mount_data(&[]).unwrap();
        assert!(fs.consistent());
        let before = fs.capacity(b"/", root).unwrap();
        let fd = fs.open(b"/data/file", root, READ | WRITE | CREATE, 0o600).unwrap();
        fs.write(fd, b"hello").unwrap();
        let allocated = fs.capacity(b"/data", root).unwrap();
        assert_eq!(allocated[1], before[1] + 5);
        assert_eq!(allocated[3], before[3] + 1);
        fs.remove(b"/data/file", root, false).unwrap();
        assert!(fs.consistent());
        assert_eq!(fs.capacity(b"/data", root), Some(allocated));
        fs.retain_files(|id| id != fd);
        assert_eq!(fs.capacity(b"/", root), Some(before));
        assert!(fs.consistent());
        fs.nodes[1].id = fs.nodes[0].id;
        assert!(!fs.consistent());
    }

    #[test]
    fn maximum_file_size_and_pool_limit() {
        let mut fs = empty();
        let root = Credentials { uid: 0, gid: 0 };
        let fd = fs.open(b"/large", root, READ | WRITE | CREATE, 0o600).unwrap();
        assert_eq!(fs.seek(fd, (MAX_FILE - 1) as i64, 0), Some((MAX_FILE - 1) as u64));
        assert_eq!(fs.write(fd, b"Z"), Some(1));
        assert_eq!(fs.capacity(b"/", root).unwrap()[1], MAX_FILE as u64);
        assert!(fs.write(fd, b"X").is_none());
        assert_eq!(fs.seek(fd, (MAX_FILE - 2) as i64, 0), Some((MAX_FILE - 2) as u64));
        let mut tail = [0xff; 2];
        assert_eq!(fs.peek(fd, &mut tail), Some(2));
        assert_eq!(&tail, b"\0Z");
        assert!(fs.consistent());
    }

    #[test]
    fn snapshot_mutation_fuzz_is_atomic() {
        let mut source = empty();
        source.mount_data(&[]).unwrap();
        let root = Credentials { uid: 0, gid: 0 };
        let file = source.open(b"/data/file", root, READ | WRITE | CREATE, 0o640).unwrap();
        source.write(file, b"sample data").unwrap();
        let snapshot = source.data_snapshot(4096).unwrap();
        let mut seed = 0x1278_456a_d930_ffffu64;
        for i in 0..15_000 {
            let mut input = snapshot.clone();
            for _ in 0..1 + i % 4 {
                seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
                let at = seed as usize % input.len();
                input[at] ^= (seed >> 32) as u8 | 1;
            }
            if i % 3 == 0 { input.truncate(seed as usize % (input.len() + 1)); }
            let mut fs = empty();
            if fs.mount_data(&input).is_none() {
                assert_eq!(fs.nodes.len(), 1);
            } else {
                let saved = fs.data_snapshot(4096).unwrap();
                assert!(empty().mount_data(&saved).is_some());
            }
        }
    }

    #[test]
    fn traversal_and_group_permissions() {
        let mut fs = empty();
        fs.mount_data(&[]).unwrap();
        let root = Credentials { uid: 0, gid: 0 };
        let group = Credentials { uid: 1000, gid: 1234 };
        fs.mkdir(b"/data/private", root, 0o700).unwrap();
        let fd = fs.open(b"/data/file", root, CREATE | WRITE, 0o640).unwrap();
        fs.set_group(b"/data/file", root, 1234).unwrap();
        assert!(fs.open(b"/data/file", group, READ, 0).is_some());
        assert!(fs.open(b"/data/file", group, WRITE, 0).is_none());
        assert!(fs.open(b"/data/private/../file", group, READ, 0).is_none());
        assert!(fs.write(fd, b"x").is_some());
    }
}
