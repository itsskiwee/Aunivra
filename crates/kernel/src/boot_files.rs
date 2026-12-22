//! Bounded, read-only access to FAT16/FAT32 boot volumes.
//!
//! Storage access is synchronous and belongs on the foreground kernel path,
//! never in an interrupt handler. x86-64 uses a discovered AHCI SATA controller
//! with DMA when available, then falls back to primary-master ATA LBA28 PIO.

#[cfg(target_arch = "x86_64")]
use aunivra_boot_protocol::BootInfo;
#[cfg(target_arch = "x86_64")]
use alloc::vec::Vec;
#[cfg(target_arch = "x86_64")]
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
const SECTOR: usize = 512;
const MAX_DIRECTORY_CLUSTERS: u32 = 256;
pub const MAX_FILE_BYTES: usize = 64 * 1024;
const MAX_FILE_CLUSTERS: usize = MAX_FILE_BYTES / SECTOR;

#[cfg(target_arch = "x86_64")]
static mut INIT_FILE: [u8; MAX_FILE_BYTES] = [0; MAX_FILE_BYTES];
#[cfg(target_arch = "x86_64")]
static INIT_FILE_LENGTH: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static INIT_ATTEMPTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Io,
    InvalidVolume,
    InvalidPath,
    NotFound,
    NotDirectory,
    IsDirectory,
    TooLarge,
    Corrupt,
}

#[derive(Clone, Copy)]
enum Directory {
    Root,
    Cluster(u32),
}

#[derive(Clone, Copy)]
struct Entry {
    name: [u8; 13],
    name_len: usize,
    directory: bool,
    cluster: u32,
    size: usize,
}

#[derive(Clone, Copy)]
enum Node {
    Directory(Directory),
    File(Entry),
}

#[derive(Clone, Copy)]
pub struct Volume {
    volume_lba: u64,
    volume_sectors: u64,
    fat_lba: u64,
    fat_sectors: u64,
    root_lba: u64,
    root_entries: u64,
    root_cluster: Option<u32>,
    root_sectors: u64,
    data_lba: u64,
    sectors_per_cluster: u64,
    cluster_count: u32,
    fat32: bool,
}

impl Volume {
    pub fn open() -> Result<Self, Error> {
        let mut sector = [0u8; SECTOR];
        read_sector(0, &mut sector)?;
        if sector[510..512] != [0x55, 0xaa] {
            return Err(Error::InvalidVolume);
        }

        let mut partition = None;
        for index in 0..4 {
            let at = 446 + index * 16;
            if sector[at + 4] == 0xef {
                let start = u32::from_le_bytes(sector[at + 8..at + 12].try_into().unwrap()) as u64;
                let count = u32::from_le_bytes(sector[at + 12..at + 16].try_into().unwrap()) as u64;
                let end = start.checked_add(count).ok_or(Error::InvalidVolume)?;
                if start == 0 || count == 0 || end > (1 << 28) {
                    return Err(Error::InvalidVolume);
                }
                partition = Some((start, count));
                break;
            }
        }
        let (volume_lba, volume_sectors) = partition.ok_or(Error::InvalidVolume)?;
        read_sector(volume_lba, &mut sector)?;
        if sector[510..512] != [0x55, 0xaa] {
            return Err(Error::InvalidVolume);
        }

        let bytes_per_sector = u16::from_le_bytes([sector[11], sector[12]]) as usize;
        let sectors_per_cluster = sector[13] as u64;
        let reserved = u16::from_le_bytes([sector[14], sector[15]]) as u64;
        let fat_count = sector[16] as u64;
        let root_entries = u16::from_le_bytes([sector[17], sector[18]]) as u64;
        let total16 = u16::from_le_bytes([sector[19], sector[20]]) as u64;
        let fat16_sectors = u16::from_le_bytes([sector[22], sector[23]]) as u64;
        let total32 = u32::from_le_bytes(sector[32..36].try_into().unwrap()) as u64;
        let total = if total16 != 0 { total16 } else { total32 };
        let fat32 = fat16_sectors == 0;
        let fat_sectors = if fat32 {
            u32::from_le_bytes(sector[36..40].try_into().unwrap()) as u64
        } else {
            fat16_sectors
        };
        let root_cluster =
            fat32.then(|| u32::from_le_bytes(sector[44..48].try_into().unwrap()) & 0x0fff_ffff);
        if bytes_per_sector != SECTOR
            || sectors_per_cluster == 0
            || !sectors_per_cluster.is_power_of_two()
            || reserved == 0
            || !(1..=2).contains(&fat_count)
            || (!fat32 && root_entries == 0)
            || (fat32 && (root_entries != 0 || root_cluster.is_none_or(|cluster| cluster < 2)))
            || fat_sectors == 0
            || total == 0
            || total > volume_sectors
        {
            return Err(Error::InvalidVolume);
        }
        let root_sectors = root_entries
            .checked_mul(32)
            .ok_or(Error::InvalidVolume)?
            .div_ceil(SECTOR as u64);
        let data_start = reserved
            .checked_add(
                fat_count
                    .checked_mul(fat_sectors)
                    .ok_or(Error::InvalidVolume)?,
            )
            .and_then(|value| value.checked_add(root_sectors))
            .ok_or(Error::InvalidVolume)?;
        if data_start >= total {
            return Err(Error::InvalidVolume);
        }
        let cluster_count = (total - data_start) / sectors_per_cluster;
        let fat_capacity = fat_sectors
            .checked_mul((SECTOR / if fat32 { 4 } else { 2 }) as u64)
            .ok_or(Error::InvalidVolume)?;
        let valid_cluster_count = if fat32 {
            (65525..0x0fff_fff5).contains(&cluster_count)
        } else {
            (4085..65525).contains(&cluster_count)
        };
        if !valid_cluster_count
            || cluster_count + 2 > fat_capacity
            || root_cluster.is_some_and(|cluster| cluster as u64 >= cluster_count + 2)
        {
            return Err(Error::InvalidVolume);
        }

        Ok(Self {
            volume_lba,
            volume_sectors: total,
            fat_lba: volume_lba
                .checked_add(reserved)
                .ok_or(Error::InvalidVolume)?,
            fat_sectors,
            root_lba: volume_lba
                .checked_add(reserved)
                .and_then(|value| value.checked_add(fat_count.checked_mul(fat_sectors)?))
                .ok_or(Error::InvalidVolume)?,
            root_entries,
            root_cluster,
            root_sectors,
            data_lba: volume_lba
                .checked_add(data_start)
                .ok_or(Error::InvalidVolume)?,
            sectors_per_cluster,
            cluster_count: cluster_count as u32,
            fat32,
        })
    }

    /// List one directory as newline-separated 8.3 names. Directories end in `/`.
    pub fn list(&self, path: &[u8], output: &mut [u8]) -> Result<usize, Error> {
        let Node::Directory(directory) = self.resolve(path)? else {
            return Err(Error::NotDirectory);
        };
        let mut used = 0usize;
        self.scan_directory(directory, |entry| {
            let suffix = usize::from(entry.directory);
            let needed = entry.name_len + suffix + 1;
            if used
                .checked_add(needed)
                .is_none_or(|end| end > output.len())
            {
                return Err(Error::TooLarge);
            }
            output[used..used + entry.name_len].copy_from_slice(&entry.name[..entry.name_len]);
            used += entry.name_len;
            if entry.directory {
                output[used] = b'/';
                used += 1;
            }
            output[used] = b'\n';
            used += 1;
            Ok(true)
        })?;
        Ok(used)
    }

    pub fn is_directory(&self, path: &[u8]) -> Result<bool, Error> {
        match self.resolve(path)? {
            Node::Directory(Directory::Root) => Ok(true),
            Node::Directory(Directory::Cluster(cluster))
                if cluster >= 2 && cluster < self.cluster_count + 2 =>
            {
                Ok(true)
            }
            Node::Directory(Directory::Cluster(_)) => Err(Error::Corrupt),
            Node::File(_) => Ok(false),
        }
    }

    /// Read a regular file into a caller-owned bounded buffer.
    pub fn read_file(&self, path: &[u8], output: &mut [u8]) -> Result<usize, Error> {
        let Node::File(file) = self.resolve(path)? else {
            return Err(Error::IsDirectory);
        };
        if file.size > MAX_FILE_BYTES || file.size > output.len() {
            return Err(Error::TooLarge);
        }
        if file.size == 0 {
            return Ok(0);
        }
        let cluster_bytes = (self.sectors_per_cluster as usize)
            .checked_mul(SECTOR)
            .ok_or(Error::Corrupt)?;
        let needed_clusters = file.size.div_ceil(cluster_bytes);
        if needed_clusters > MAX_FILE_CLUSTERS {
            return Err(Error::TooLarge);
        }
        let mut visited = [0u32; MAX_FILE_CLUSTERS];
        let mut cluster = file.cluster;
        let mut written = 0;
        let mut sector = [0u8; SECTOR];
        for index in 0..needed_clusters {
            if cluster < 2
                || cluster >= self.cluster_count + 2
                || visited[..index].contains(&cluster)
            {
                return Err(Error::Corrupt);
            }
            visited[index] = cluster;
            let first = self.cluster_lba(cluster)?;
            for offset in 0..self.sectors_per_cluster {
                if written == file.size {
                    break;
                }
                self.read_volume_sector(
                    first.checked_add(offset).ok_or(Error::Corrupt)?,
                    &mut sector,
                )?;
                let count = (file.size - written).min(SECTOR);
                output[written..written + count].copy_from_slice(&sector[..count]);
                written += count;
            }
            let next = self.next_cluster(cluster)?;
            if index + 1 == needed_clusters {
                if !self.is_end_cluster(next) {
                    return Err(Error::Corrupt);
                }
            } else if next < 2 || next >= self.cluster_count + 2 {
                return Err(Error::Corrupt);
            } else {
                cluster = next;
            }
        }
        (written == file.size)
            .then_some(written)
            .ok_or(Error::Corrupt)
    }

    fn resolve(&self, path: &[u8]) -> Result<Node, Error> {
        if path.is_empty() || path[0] != b'/' {
            return Err(Error::InvalidPath);
        }
        let mut parts = path
            .split(|byte| *byte == b'/')
            .filter(|part| !part.is_empty())
            .peekable();
        let mut directory = Directory::Root;
        while let Some(part) = parts.next() {
            if part == b"." || part == b".." {
                return Err(Error::InvalidPath);
            }
            let entry = self.find_entry(directory, part)?.ok_or(Error::NotFound)?;
            if parts.peek().is_none() {
                return Ok(if entry.directory {
                    Node::Directory(Directory::Cluster(entry.cluster))
                } else {
                    Node::File(entry)
                });
            }
            if !entry.directory {
                return Err(Error::NotDirectory);
            }
            directory = Directory::Cluster(entry.cluster);
        }
        Ok(Node::Directory(Directory::Root))
    }

    fn find_entry(&self, directory: Directory, name: &[u8]) -> Result<Option<Entry>, Error> {
        let short = short_name(name).ok_or(Error::InvalidPath)?;
        let mut found = None;
        self.scan_directory(directory, |entry| {
            if entry_short_name(&entry) == short {
                found = Some(entry);
                Ok(false)
            } else {
                Ok(true)
            }
        })?;
        Ok(found)
    }

    fn scan_directory(
        &self,
        directory: Directory,
        mut visit: impl FnMut(Entry) -> Result<bool, Error>,
    ) -> Result<(), Error> {
        let mut sector = [0u8; SECTOR];
        match directory {
            Directory::Root => {
                if let Some(cluster) = self.root_cluster {
                    return self.scan_directory(Directory::Cluster(cluster), visit);
                }
                let mut index = 0u64;
                for offset in 0..self.root_sectors {
                    self.read_volume_sector(self.root_lba + offset, &mut sector)?;
                    for raw in sector.as_chunks::<32>().0 {
                        if index >= self.root_entries || raw[0] == 0 {
                            return Ok(());
                        }
                        index += 1;
                        if let Some(entry) = decode_entry(raw, self.fat32)
                            && !visit(entry)?
                        {
                            return Ok(());
                        }
                    }
                }
            }
            Directory::Cluster(mut cluster) => {
                for _ in 0..MAX_DIRECTORY_CLUSTERS {
                    if cluster < 2 || cluster >= self.cluster_count + 2 {
                        return Err(Error::Corrupt);
                    }
                    let first = self.cluster_lba(cluster)?;
                    for offset in 0..self.sectors_per_cluster {
                        self.read_volume_sector(first + offset, &mut sector)?;
                        for raw in sector.as_chunks::<32>().0 {
                            if raw[0] == 0 {
                                return Ok(());
                            }
                            if let Some(entry) = decode_entry(raw, self.fat32)
                                && !visit(entry)?
                            {
                                return Ok(());
                            }
                        }
                    }
                    match self.next_cluster(cluster)? {
                        next if self.is_end_cluster(next) => return Ok(()),
                        next if next >= 2 && next < self.cluster_count + 2 => cluster = next,
                        _ => return Err(Error::Corrupt),
                    }
                }
                return Err(Error::Corrupt);
            }
        }
        Ok(())
    }

    fn cluster_lba(&self, cluster: u32) -> Result<u64, Error> {
        if cluster < 2 || cluster >= self.cluster_count + 2 {
            return Err(Error::Corrupt);
        }
        self.data_lba
            .checked_add(
                (cluster as u64 - 2)
                    .checked_mul(self.sectors_per_cluster)
                    .ok_or(Error::Corrupt)?,
            )
            .filter(|lba| lba < &(self.volume_lba + self.volume_sectors))
            .ok_or(Error::Corrupt)
    }

    fn next_cluster(&self, cluster: u32) -> Result<u32, Error> {
        let width = if self.fat32 { 4 } else { 2 };
        let byte = (cluster as u64).checked_mul(width).ok_or(Error::Corrupt)?;
        let fat_sector = byte / SECTOR as u64;
        if fat_sector >= self.fat_sectors {
            return Err(Error::Corrupt);
        }
        let lba = self.fat_lba.checked_add(fat_sector).ok_or(Error::Corrupt)?;
        let mut sector = [0u8; SECTOR];
        self.read_volume_sector(lba, &mut sector)?;
        let offset = (byte % SECTOR as u64) as usize;
        Ok(if self.fat32 {
            u32::from_le_bytes(sector[offset..offset + 4].try_into().unwrap()) & 0x0fff_ffff
        } else {
            u16::from_le_bytes([sector[offset], sector[offset + 1]]) as u32
        })
    }

    fn is_end_cluster(&self, cluster: u32) -> bool {
        if self.fat32 {
            cluster >= 0x0fff_fff8
        } else {
            cluster >= 0x0000_fff8
        }
    }

    fn read_volume_sector(&self, lba: u64, output: &mut [u8; SECTOR]) -> Result<(), Error> {
        if lba < self.volume_lba
            || lba
                >= self
                    .volume_lba
                    .checked_add(self.volume_sectors)
                    .ok_or(Error::Corrupt)?
        {
            return Err(Error::Corrupt);
        }
        read_sector(lba, output)
    }
}

#[cfg(target_arch = "x86_64")]
pub fn load_init(info: &BootInfo, path: Option<&[u8]>) -> Option<&'static [u8]> {
    if INIT_ATTEMPTED.swap(true, Ordering::AcqRel) { return None; }
    // SAFETY: this function writes the boot buffer once, before publishing its length.
    let image = unsafe { &mut *core::ptr::addr_of_mut!(INIT_FILE) };
    if path.is_none() && (info.user_image_physical != 0 || info.user_image_size != 0) {
        if info.user_image_physical == 0
            || info.user_image_size == 0
            || info.user_image_size > MAX_FILE_BYTES as u64
            || info.user_image_physical & 4095 != 0
            || info.user_image_physical >= (1 << 32)
            || info
                .user_image_physical
                .checked_add(info.user_image_size)
                .is_none()
        {
            return None;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(
                info.user_image_physical as *const u8,
                image.as_mut_ptr(),
                info.user_image_size as usize,
            );
        }
        #[cfg(feature = "verified-boot")]
        if !crate::verified_programs::init_allowed(&image[..info.user_image_size as usize]) {
            crate::serial_line("AUNIVRA: INIT_AUTHENTICATION_FAILED");
            return None;
        }
        INIT_FILE_LENGTH.store(info.user_image_size as usize, Ordering::Release);
        return Some(&image[..info.user_image_size as usize]);
    }
    let volume = Volume::open().ok()?;
    let length = volume.read_file(path.unwrap_or(b"/AUNIVRA/INIT.ELF"), image).ok()?;
    #[cfg(feature = "verified-boot")]
    if !crate::verified_programs::init_allowed(&image[..length]) {
        crate::serial_line("AUNIVRA: INIT_AUTHENTICATION_FAILED");
        return None;
    }
    INIT_FILE_LENGTH.store(length, Ordering::Release);
    Some(&image[..length])
}

#[cfg(target_arch = "x86_64")]
pub fn load_program(path: &[u8]) -> Result<Vec<u8>, Error> {
    let mut image = Vec::new();
    image.try_reserve_exact(MAX_FILE_BYTES).map_err(|_| Error::TooLarge)?;
    image.resize(MAX_FILE_BYTES, 0);
    let volume = Volume::open()?;
    let length = volume.read_file(path, &mut image)?;
    image.truncate(length);
    #[cfg(feature = "verified-boot")]
    if !crate::verified_programs::allowed(&image) {
        crate::serial_line("AUNIVRA: PROGRAM_AUTHENTICATION_FAILED");
        return Err(Error::InvalidPath);
    }
    Ok(image)
}

#[cfg(target_arch = "x86_64")]
pub fn cached_init() -> Option<&'static [u8]> {
    let length = INIT_FILE_LENGTH.load(Ordering::Acquire);
    (length != 0).then(|| unsafe { &*core::ptr::addr_of!(INIT_FILE) }[..length].as_ref())
}

fn decode_entry(raw: &[u8], fat32: bool) -> Option<Entry> {
    if raw.len() != 32 || raw[0] == 0xe5 || raw[11] & 0x08 != 0 || raw[11] == 0x0f {
        return None;
    }
    if raw[0] == b'.' {
        return None;
    }
    let mut name = [0u8; 13];
    let base_len = raw[..8].iter().rposition(|byte| *byte != b' ')? + 1;
    for (target, source) in name[..base_len].iter_mut().zip(&raw[..base_len]) {
        *target = source.to_ascii_uppercase();
    }
    let ext_len = raw[8..11]
        .iter()
        .rposition(|byte| *byte != b' ')
        .map_or(0, |i| i + 1);
    let mut name_len = base_len;
    if ext_len != 0 {
        name[name_len] = b'.';
        name_len += 1;
        for (target, source) in name[name_len..name_len + ext_len]
            .iter_mut()
            .zip(&raw[8..8 + ext_len])
        {
            *target = source.to_ascii_uppercase();
        }
        name_len += ext_len;
    }
    Some(Entry {
        name,
        name_len,
        directory: raw[11] & 0x10 != 0,
        cluster: u16::from_le_bytes([raw[26], raw[27]]) as u32
            | if fat32 {
                (u16::from_le_bytes([raw[20], raw[21]]) as u32) << 16
            } else {
                0
            },
        size: u32::from_le_bytes(raw[28..32].try_into().ok()?) as usize,
    })
}

fn entry_short_name(entry: &Entry) -> [u8; 11] {
    let mut short = [b' '; 11];
    let dot = entry.name[..entry.name_len]
        .iter()
        .position(|byte| *byte == b'.');
    let base_len = dot.unwrap_or(entry.name_len);
    short[..base_len].copy_from_slice(&entry.name[..base_len]);
    if let Some(dot) = dot {
        let ext_len = entry.name_len - dot - 1;
        short[8..8 + ext_len].copy_from_slice(&entry.name[dot + 1..entry.name_len]);
    }
    short
}

fn short_name(name: &[u8]) -> Option<[u8; 11]> {
    if name.is_empty() || name == b"." || name == b".." {
        return None;
    }
    let mut result = [b' '; 11];
    let mut dot = None;
    for (index, byte) in name.iter().copied().enumerate() {
        if byte == b'.' {
            if dot.is_some() || index == 0 || index + 1 == name.len() {
                return None;
            }
            dot = Some(index);
            continue;
        }
        let upper = byte.to_ascii_uppercase();
        if !upper.is_ascii_alphanumeric() && !b"_$~!#%&-{}()@'`".contains(&upper) {
            return None;
        }
        let target = if let Some(dot) = dot {
            if index - dot > 3 {
                return None;
            }
            8 + index - dot - 1
        } else {
            if index >= 8 {
                return None;
            }
            index
        };
        result[target] = upper;
    }
    Some(result)
}

fn read_sector(lba: u64, output: &mut [u8; SECTOR]) -> Result<(), Error> {
    crate::storage::read_sector(lba, output).map_err(|()| Error::Io)
}
