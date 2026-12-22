//! A small in-memory filesystem. File descriptions survive unlink and share
//! their offsets across descriptor duplication and fork.
use crate::sync::SpinLock;
use alloc::vec::Vec;

const MAX_PATH: usize = 255;
const MAX_FILE: usize = 1 << 20;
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
    mode: u16,
    data: Vec<u8>,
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
        if fs.insert(path, true, 0, mode).is_none() {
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
        for node in &self.nodes {
            let Some(path) = node.path else {
                continue;
            };
            let name = &path.bytes[..path.len];
            if name != b"/data" && !name.starts_with(b"/data/") {
                continue;
            }
            let size = 13usize
                .checked_add(name.len())?
                .checked_add(node.data.len())?;
            if output.len().checked_add(size)? > limit || node.owner > u32::MAX as u64 {
                return None;
            }
            output.try_reserve(size).ok()?;
            output.extend_from_slice(&(name.len() as u16).to_le_bytes());
            output.extend_from_slice(&node.mode.to_le_bytes());
            output.extend_from_slice(&(node.owner as u32).to_le_bytes());
            output.push(u8::from(node.directory));
            output.extend_from_slice(&(node.data.len() as u32).to_le_bytes());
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
                self.insert(Path::parse(b"/data")?, true, 0, 0o777)?;
                return Some(());
            }
            let mut at = 0usize;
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
                let i = self.insert(path, directory, owner, mode)?;
                self.nodes[i].data.try_reserve_exact(size).ok()?;
                self.nodes[i].data.extend_from_slice(data);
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
    fn allowed(node: &Node, uid: u64, bits: u16) -> bool {
        uid == 0 || ((node.mode >> if uid == node.owner { 6 } else { 0 }) & bits) == bits
    }

    fn traverse(&self, path: Path, uid: u64) -> Option<()> {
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
    fn resolve(&self, name: &[u8], uid: u64) -> Option<Path> {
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

    fn writable_parent(&self, path: Path, uid: u64) -> Option<()> {
        self.traverse(path, uid)?;
        let node = &self.nodes[self.find(path.parent()?)?];
        (node.directory && Self::allowed(node, uid, 3)).then_some(())
    }

    fn insert(&mut self, path: Path, directory: bool, owner: u64, mode: u16) -> Option<usize> {
        self.nodes.try_reserve(1).ok()?;
        let id = self.id()?;
        self.nodes.push(Node {
            id,
            path: Some(path),
            directory,
            owner,
            mode: mode & 0o777,
            data: Vec::new(),
        });
        Some(self.nodes.len() - 1)
    }

    pub fn open(&mut self, name: &[u8], uid: u64, flags: u64, mode: u64) -> Option<u64> {
        if flags & !31 != 0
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
                self.insert(path, false, uid, mode as u16)?
            }
            None => return None,
        };
        let node = &mut self.nodes[index];
        if node.directory
            || exists.is_some()
                && (flags & READ != 0 && !Self::allowed(node, uid, 4)
                    || flags & WRITE != 0 && !Self::allowed(node, uid, 2))
        {
            return None;
        }
        if flags & TRUNCATE != 0 {
            node.data.clear();
        }
        self.files.push(OpenFile {
            id: handle,
            node: node.id,
            offset: 0,
            flags,
        });
        Some(handle)
    }

    pub fn mkdir(&mut self, name: &[u8], uid: u64, mode: u64) -> Option<()> {
        if mode > 0o777 {
            return None;
        }
        let path = self.resolve(name, uid)?;
        if self.find(path).is_some() {
            return None;
        }
        self.writable_parent(path, uid)?;
        self.insert(path, true, uid, mode as u16).map(|_| ())
    }

    pub fn remove(&mut self, name: &[u8], uid: u64, directory: bool) -> Option<()> {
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
        self.collect();
        Some(())
    }

    pub fn chmod(&mut self, name: &[u8], uid: u64, mode: u64) -> Option<()> {
        if mode > 0o777 {
            return None;
        }
        let path = self.resolve(name, uid)?;
        self.traverse(path, uid)?;
        let i = self.find(path)?;
        if uid != 0 && self.nodes[i].owner != uid {
            return None;
        }
        self.nodes[i].mode = mode as u16;
        Some(())
    }

    /// Size, mode, kind (1 file, 2 directory), and owner.
    pub fn stat(&self, name: &[u8], uid: u64) -> Option<[u64; 4]> {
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

    pub fn list(&self, name: &[u8], uid: u64, output: &mut [u8]) -> Option<usize> {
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

    fn indices(&self, handle: u64) -> Option<(usize, usize)> {
        let f = self.files.iter().position(|f| f.id == handle)?;
        let n = self.nodes.iter().position(|n| n.id == self.files[f].node)?;
        Some((f, n))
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
        let (f, _) = self.indices(handle)?;
        self.files[f].offset = self.files[f].offset.checked_add(count)?;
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
        let data = &mut self.nodes[n].data;
        if end > data.len() {
            data.try_reserve(end - data.len()).ok()?;
            data.resize(end, 0);
        }
        data[start..end].copy_from_slice(bytes);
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
