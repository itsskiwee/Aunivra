//! Optional x86-64 boot configuration from the read-only boot volume.
#[cfg(not(feature = "verified-boot"))]
use crate::boot_files::{Error, Volume};

#[cfg(not(feature = "verified-boot"))]
const MAX_BYTES: usize = 512;
const MAX_PATH: usize = 21;
#[cfg(not(feature = "verified-boot"))]
const PREFIX: &[u8] = b"/AUNIVRA/";

pub struct BootConfig {
    pub recovery: bool,
    path: [u8; MAX_PATH],
    length: usize,
}

impl BootConfig {
    const fn default_config() -> Self {
        Self { recovery: false, path: [0; MAX_PATH], length: 0 }
    }

    pub fn init_path(&self) -> Option<&[u8]> {
        (self.length != 0).then_some(&self.path[..self.length])
    }

    #[cfg(not(feature = "verified-boot"))]
    fn parse(bytes: &[u8]) -> Option<Self> {
        let mut config = Self::default_config();
        let mut mode_seen = false;
        for line in bytes.split(|&b| b == b'\n') {
            let line = line.trim_ascii();
            if line.is_empty() || line[0] == b'#' { continue; }
            let split = line.iter().position(|&b| b == b'=')?;
            let key = line[..split].trim_ascii();
            let value = line[split + 1..].trim_ascii();
            if key.eq_ignore_ascii_case(b"mode") && !mode_seen {
                mode_seen = true;
                config.recovery = if value.eq_ignore_ascii_case(b"recovery") { true }
                    else if value.eq_ignore_ascii_case(b"normal") { false } else { return None; };
            } else if key.eq_ignore_ascii_case(b"init") && config.length == 0 {
                if value.len() > MAX_PATH || value.len() <= PREFIX.len() + 4
                    || !value[..PREFIX.len()].eq_ignore_ascii_case(PREFIX)
                    || !value[value.len() - 4..].eq_ignore_ascii_case(b".ELF") { return None; }
                let name = &value[PREFIX.len()..value.len() - 4];
                if name.len() > 8 || !name.iter().all(u8::is_ascii_alphanumeric) { return None; }
                config.path[..value.len()].copy_from_slice(value);
                config.length = value.len();
            } else { return None; }
        }
        if config.recovery && config.length != 0 { return None; }
        Some(config)
    }
}

/// Verified boot ignores the mutable configuration and always authenticates INIT.
pub fn read() -> BootConfig {
    #[cfg(feature = "verified-boot")]
    { return BootConfig::default_config(); }
    #[cfg(not(feature = "verified-boot"))]
    {
        let Ok(volume) = Volume::open() else { return BootConfig::default_config(); };
        let mut bytes = [0u8; MAX_BYTES];
        match volume.read_file(b"/AUNIVRA/BOOT.CFG", &mut bytes) {
            Err(Error::NotFound) => BootConfig::default_config(),
            Ok(length) => match BootConfig::parse(&bytes[..length]) {
                Some(config) => config,
                None => {
                    crate::serial_line("AUNIVRA: BOOT_CONFIG_INVALID");
                    BootConfig { recovery: true, ..BootConfig::default_config() }
                }
            },
            Err(_) => {
                crate::serial_line("AUNIVRA: BOOT_CONFIG_READ_FAILED");
                BootConfig { recovery: true, ..BootConfig::default_config() }
            }
        }
    }
}
