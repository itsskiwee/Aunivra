//! Optional, two-slot persistent volume on an explicitly formatted MBR partition.
//! A slot becomes visible only after its payload is flushed and its header is written.
use crate::{storage, sync::SpinLock, vfs};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

const SECTOR: usize = 512;
const SLOT_SECTORS: u64 = 2049;
const PAYLOAD: usize = (SLOT_SECTORS as usize - 1) * SECTOR;
const MAGIC: &[u8; 8] = b"AUNIDSK1";
const PARTITION: u8 = 0xda;

#[derive(Clone, Copy)]
struct Volume {
    start: u64,
    slot: u64,
    generation: u64,
}

static VOLUME: SpinLock<Option<Volume>> = SpinLock::new(None);
static ATTEMPTED: AtomicBool = AtomicBool::new(false);

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn header(generation: u64, payload: &[u8]) -> [u8; SECTOR] {
    let mut sector = [0; SECTOR];
    sector[..8].copy_from_slice(MAGIC);
    sector[8..12].copy_from_slice(&1u32.to_le_bytes());
    sector[16..24].copy_from_slice(&generation.to_le_bytes());
    sector[24..28].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    sector[28..32].copy_from_slice(&crc32(payload).to_le_bytes());
    let checksum = crc32(&sector[..32]);
    sector[32..36].copy_from_slice(&checksum.to_le_bytes());
    sector
}

fn partition() -> Option<u64> {
    let mut mbr = [0; SECTOR];
    storage::read_sector(0, &mut mbr).ok()?;
    if mbr[510..] != [0x55, 0xaa] {
        return None;
    }
    let mut found = None;
    let mut ranges = [(0u64, 0u64); 4];
    for (i, entry) in mbr[446..510].chunks_exact(16).enumerate() {
        let kind = entry[4];
        if kind == 0 {
            continue;
        }
        // A protective GPT entry makes this MBR unsuitable for writes.
        if kind == 0xee {
            return None;
        }
        let start = u32::from_le_bytes(entry[8..12].try_into().ok()?) as u64;
        let count = u32::from_le_bytes(entry[12..16].try_into().ok()?) as u64;
        let end = start.checked_add(count)?;
        if start < 2048 || count == 0 || end > 1 << 28 {
            return None;
        }
        if ranges[..i].iter().any(|&(a, b)| a < end && start < b) {
            return None;
        }
        ranges[i] = (start, end);
        if kind == PARTITION {
            if found.is_some() || count != 2 * SLOT_SECTORS {
                return None;
            }
            found = Some(start);
        }
    }
    found
}

fn read_slot(start: u64, slot: u64) -> Option<(u64, Vec<u8>)> {
    let base = start + slot * SLOT_SECTORS;
    let mut sector = [0; SECTOR];
    storage::read_sector(base, &mut sector).ok()?;
    if &sector[..8] != MAGIC
        || u32::from_le_bytes(sector[8..12].try_into().ok()?) != 1
        || crc32(&sector[..32]) != u32::from_le_bytes(sector[32..36].try_into().ok()?)
    {
        return None;
    }
    let generation = u64::from_le_bytes(sector[16..24].try_into().ok()?);
    let length = u32::from_le_bytes(sector[24..28].try_into().ok()?) as usize;
    let checksum = u32::from_le_bytes(sector[28..32].try_into().ok()?);
    if generation == 0 || length > PAYLOAD {
        return None;
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length).ok()?;
    for i in 0..length.div_ceil(SECTOR) {
        storage::read_sector(base + 1 + i as u64, &mut sector).ok()?;
        let n = (length - bytes.len()).min(SECTOR);
        bytes.extend_from_slice(&sector[..n]);
    }
    (crc32(&bytes) == checksum).then_some((generation, bytes))
}

pub fn mount() {
    if ATTEMPTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let Some(start) = partition() else {
        return;
    };
    let slots = [read_slot(start, 0), read_slot(start, 1)];
    let order = if slots[1].as_ref().map_or(0, |s| s.0) > slots[0].as_ref().map_or(0, |s| s.0) {
        [1usize, 0]
    } else {
        [0usize, 1]
    };
    for slot in order {
        if let Some((generation, bytes)) = &slots[slot] {
            if vfs::lock().mount_data(bytes).is_some() {
                *VOLUME.lock() = Some(Volume {
                    start,
                    slot: slot as u64,
                    generation: *generation,
                });
                crate::serial_line("AUNIVRA: DATA_VOLUME_MOUNTED");
                return;
            }
        }
    }
    crate::serial_line("AUNIVRA: DATA_VOLUME_INVALID");
}

pub fn sync() -> bool {
    let mut volume = VOLUME.lock();
    let Some(current) = *volume else {
        return false;
    };
    let Some(generation) = current.generation.checked_add(1) else {
        return false;
    };
    let Some(payload) = vfs::lock().data_snapshot(PAYLOAD) else {
        return false;
    };
    let slot = 1 - current.slot;
    let base = current.start + slot * SLOT_SECTORS;
    for (i, chunk) in payload.chunks(SECTOR).enumerate() {
        let mut sector = [0; SECTOR];
        sector[..chunk.len()].copy_from_slice(chunk);
        if storage::write_sector(base + 1 + i as u64, &sector).is_err() {
            return false;
        }
    }
    if storage::flush().is_err()
        || storage::write_sector(base, &header(generation, &payload)).is_err()
        || storage::flush().is_err()
    {
        return false;
    }
    // Verify the committed slot before replacing the in-memory generation.
    if !read_slot(current.start, slot).is_some_and(|(g, bytes)| g == generation && bytes == payload)
    {
        return false;
    }
    *volume = Some(Volume {
        start: current.start,
        slot,
        generation,
    });
    true
}
