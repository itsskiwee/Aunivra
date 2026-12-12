//! The boot master holds a read-only ustar archive at LBA 49. A separate
//! primary slave holds twelve small files. Only the foreground owns Storage.
use crate::{
    Console,
    ata_pio::{self, DATA_SECTORS, Disk, Sector},
    write_decimal, write_hex_byte,
};
use aunivra_tiny_abi::{Result, error::*};

pub struct Storage {
    block: Sector,
    directory: Sector,
}

static mut STORAGE: Storage = Storage {
    block: [0; 512],
    directory: [0; 512],
};

#[derive(Clone, Copy)]
pub struct File {
    disk: Disk,
    lba: u32,
    pub size: usize,
}

fn valid_name(name: &[u8]) -> bool {
    (1..=32).contains(&name.len())
        && name[0] != b'.'
        && name
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(b))
}

fn octal(field: &[u8]) -> Result<u32> {
    field.iter().try_fold(0u32, |n, &b| {
        if !(b'0'..=b'7').contains(&b) {
            return Err(CORRUPT);
        }
        n.checked_mul(8)
            .and_then(|n| n.checked_add(u32::from(b - b'0')))
            .ok_or(CORRUPT)
    })
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

fn crc32(mut crc: u32, bytes: &[u8]) -> u32 {
    crc = !crc;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

// Each directory describes fixed slots, never disk addresses supplied by media.
// A record contains name[32], size[2], bank, reserved and the data CRC32.
const SLOTS: usize = 12;
const RECORD: usize = 40;
const FIRST: usize = 508 - SLOTS * RECORD;
const MAX_FILE: usize = 4096;

fn record(directory: &Sector, i: usize) -> &[u8] {
    &directory[FIRST + i * RECORD..FIRST + (i + 1) * RECORD]
}

fn name(entry: &[u8]) -> &[u8] {
    entry[..32].split(|&b| b == 0).next().unwrap()
}

fn valid(directory: &Sector, copy: u32) -> bool {
    if &directory[..8] != b"AUNIFS01"
        || word(&directory[8..]) & 1 != copy
        || crc32(0, &directory[..508]) != word(&directory[508..])
    {
        return false;
    }
    for i in 0..SLOTS {
        let entry = record(directory, i);
        if entry.iter().all(|&b| b == 0) {
            continue;
        }
        let key = name(entry);
        if !valid_name(key)
            || entry[key.len()..32].iter().any(|&b| b != 0)
            || entry[34] > 1
            || entry[35] != 0
            || u16::from_le_bytes([entry[32], entry[33]]) as usize > MAX_FILE
            || (0..i).any(|j| name(record(directory, j)).eq_ignore_ascii_case(key))
        {
            return false;
        }
    }
    true
}

fn bank_lba(slot: usize, bank: u8) -> u32 {
    2 + 16 * slot as u32 + 8 * u32::from(bank)
}

impl Storage {
    fn mount(&mut self) -> Result<()> {
        if Disk::Data.identify(&mut self.block)? != DATA_SECTORS {
            return Err(CORRUPT);
        }
        Disk::Data.read(0, &mut self.directory)?;
        Disk::Data.read(1, &mut self.block)?;
        match (valid(&self.directory, 0), valid(&self.block, 1)) {
            (false, false) => return Err(CORRUPT),
            (true, false) => {}
            (false, true) => self.directory.copy_from_slice(&self.block),
            (true, true) => {
                let a = word(&self.directory[8..]);
                let b = word(&self.block[8..]);
                if a.wrapping_add(1) == b {
                    self.directory.copy_from_slice(&self.block);
                } else if b.wrapping_add(1) != a {
                    return Err(CORRUPT);
                }
            }
        }
        Ok(())
    }

    fn lookup(&self, key: &[u8]) -> Option<usize> {
        (0..SLOTS).find(|&i| name(record(&self.directory, i)).eq_ignore_ascii_case(key))
    }

    /// Write the inactive bank, flush, then publish a new directory in the
    /// other sector. A reset before publication leaves the previous copy usable.
    pub fn change(&mut self, path: &[u8], contents: Option<&[u8]>) -> Result<()> {
        let key = path.strip_prefix(b"data/").ok_or(READ_ONLY)?;
        if !valid_name(key) {
            return Err(INVALID);
        }
        if contents.is_some_and(|b| b.len() > MAX_FILE) {
            return Err(TOO_BIG);
        }
        self.mount()?;
        let i = match self.lookup(key) {
            Some(i) => i,
            None if contents.is_none() => return Err(MISSING),
            None => self.lookup(b"").ok_or(FULL)?,
        };
        let slot = FIRST + i * RECORD;
        let entry = &mut self.directory[slot..slot + RECORD];
        let bank = entry[34] ^ 1;
        entry.fill(0);
        if let Some(data) = contents {
            for (n, piece) in data.chunks(512).enumerate() {
                self.block[..piece.len()].copy_from_slice(piece);
                self.block[piece.len()..].fill(0);
                ata_pio::write_data(bank_lba(i, bank) + n as u32, &self.block)?;
            }
            if !data.is_empty() {
                ata_pio::flush_data()?;
            }
            entry[..key.len()].copy_from_slice(key);
            entry[32..34].copy_from_slice(&(data.len() as u16).to_le_bytes());
            entry[34] = bank;
            entry[36..].copy_from_slice(&crc32(0, data).to_le_bytes());
        }
        let generation = word(&self.directory[8..]).wrapping_add(1);
        self.directory[8..12].copy_from_slice(&generation.to_le_bytes());
        let crc = crc32(0, &self.directory[..508]);
        self.directory[508..].copy_from_slice(&crc.to_le_bytes());
        ata_pio::write_data(generation & 1, &self.directory)?;
        ata_pio::flush_data()
    }

    fn boot(&mut self, wanted: &[u8], emit: &mut dyn FnMut(&[u8])) -> Result<Option<File>> {
        let capacity = Disk::Boot.identify(&mut self.block)?;
        let mut lba = 49;
        for index in 0..=32 {
            if lba >= capacity {
                return Err(CORRUPT);
            }
            let header = &mut self.block;
            Disk::Boot.read(lba, header)?;
            if header.iter().all(|&b| b == 0) {
                return Ok(None);
            }
            if index == 32
                || &header[257..265] != b"ustar\x0000"
                || header[135] != 0
                || &header[154..156] != b"\0 "
                || header[156] != b'0'
                || header[345] != 0
                || header[32] != 0
            {
                return Err(CORRUPT);
            }
            let check = octal(&header[148..154])?;
            header[148..156].fill(b' ');
            if header.iter().map(|&b| u32::from(b)).sum::<u32>() != check {
                return Err(CORRUPT);
            }
            let key = name(header);
            let size = octal(&header[124..135])?;
            let count = size.div_ceil(512);
            lba += 1;
            if !valid_name(key) || size > 32768 || count > capacity - lba {
                return Err(CORRUPT);
            }
            if key.eq_ignore_ascii_case(wanted) {
                return Ok(Some(File {
                    disk: Disk::Boot,
                    lba,
                    size: size as usize,
                }));
            }
            emit(key);
            lba += count;
        }
        Err(CORRUPT)
    }

    pub fn list(&mut self, path: &[u8], emit: &mut dyn FnMut(&[u8])) -> Result<()> {
        match path {
            b"" | b"/" => {
                self.boot(b"", emit)?;
                emit(b"data/");
            }
            b"data" | b"data/" => {
                self.mount()?;
                for i in 0..SLOTS {
                    let key = name(record(&self.directory, i));
                    if !key.is_empty() {
                        emit(key);
                    }
                }
            }
            _ => return Err(INVALID),
        }
        Ok(())
    }

    pub fn open(&mut self, path: &[u8]) -> Result<File> {
        let Some(key) = path.strip_prefix(b"data/") else {
            if !valid_name(path) {
                return Err(MISSING);
            }
            return self.boot(path, &mut |_| {})?.ok_or(MISSING);
        };
        if !valid_name(key) {
            return Err(INVALID);
        }
        self.mount()?;
        let i = self.lookup(key).ok_or(MISSING)?;
        let entry = record(&self.directory, i);
        let file = File {
            disk: Disk::Data,
            lba: bank_lba(i, entry[34]),
            size: u16::from_le_bytes([entry[32], entry[33]]) as usize,
        };
        let expected = word(&entry[36..]);
        let mut crc = 0;
        self.visit(file, 0, file.size, &mut |part| crc = crc32(crc, part))?;
        if crc != expected {
            return Err(CORRUPT);
        }
        Ok(file)
    }

    fn visit(
        &mut self,
        file: File,
        mut offset: usize,
        mut len: usize,
        emit: &mut dyn FnMut(&[u8]),
    ) -> Result<()> {
        if offset > file.size || len > file.size - offset {
            return Err(CORRUPT);
        }
        while len != 0 {
            file.disk
                .read(file.lba + (offset / 512) as u32, &mut self.block)?;
            let start = offset % 512;
            let count = len.min(512 - start);
            emit(&self.block[start..start + count]);
            len -= count;
            offset += count;
        }
        Ok(())
    }

    #[cfg(feature = "programs")]
    pub fn read(&mut self, file: File, offset: usize, dest: &mut [u8]) -> Result<()> {
        let mut pos = 0;
        self.visit(file, offset, dest.len(), &mut |part| {
            dest[pos..pos + part.len()].copy_from_slice(part);
            pos += part.len();
        })
    }

    fn command(&mut self, c: &mut Console, cmd: &[u8], args: &[u8]) -> Result<()> {
        match cmd {
            b"disk" => {
                let n = Disk::Boot.identify(&mut self.block)?;
                c.write(b"Primary ATA master: ");
                write_decimal(c, n);
                c.write(b" LBA28 sectors\n");
                c.write(if self.mount().is_ok() {
                    b"data/ ready\n"
                } else {
                    b"data/ unavailable\n"
                });
            }
            b"readsector" => {
                let Some(lba) = crate::parse_decimal(args) else {
                    c.write(b"usage: readsector LBA\n");
                    return Ok(());
                };
                if lba >= Disk::Boot.identify(&mut self.block)? {
                    c.write(b"LBA28 out of range\n");
                    return Ok(());
                }
                Disk::Boot.read(lba, &mut self.block)?;
                for pair in self.block[..16].as_chunks::<2>().0 {
                    write_hex_byte(c, pair[0]);
                    write_hex_byte(c, pair[1]);
                    c.put(b' ');
                }
                c.put(b'\n');
            }
            b"ls" => self.list(args, &mut |key| {
                c.write(key);
                c.put(b'\n');
            })?,
            b"cat" => {
                let file = self.open(args)?;
                self.visit(file, 0, file.size, &mut |part| c.text(part))?;
                c.put(b'\n');
            }
            b"save" => {
                let (path, text) = crate::split(args);
                self.change(path, Some(text))?;
                c.write(b"saved\n");
            }
            b"rm" => {
                self.change(args, None)?;
                c.write(b"removed\n");
            }
            #[cfg(feature = "programs")]
            b"run" => crate::task::run(c, self, args)?,
            _ => c.write(b"unknown command; type help\n"),
        }
        Ok(())
    }
}

pub fn command(c: &mut Console, cmd: &[u8], args: &[u8]) {
    // Sole entry, called from the non-reentrant command loop. Trap stubs
    // always return to this same foreground stack before servicing a syscall.
    let ptr = &raw mut STORAGE;
    let storage = unsafe { &mut *ptr };
    if let Err(err) = storage.command(c, cmd, args) {
        c.write(match err {
            MISSING => b"file not found\n",
            READ_ONLY => b"read-only boot volume\n",
            FULL => b"data volume full\n",
            TOO_BIG => b"too large\n",
            CORRUPT => b"invalid volume\n",
            NO_DEVICE => b"disk failed: no device\n",
            IO => b"disk failed: I/O error\n",
            TIMEOUT => b"disk failed: timeout\n",
            _ => b"invalid name or program\n",
        });
    }
}
