//! A standalone line editor. No kernel symbols, allocator or firmware calls.
#![no_std]
#![no_main]

use aunivra_tiny_abi::{
    PAGE, Result, entry, error,
    user::{self, Args},
};
entry!(main);

fn edit(path: &[u8], buffer: &mut [u8]) -> Result<()> {
    match user::read(path, buffer) {
        Ok(n) => {
            user::write(b"Current: ")?;
            user::write(&buffer[..n])?;
            user::write(b"\n")?;
        }
        Err(error::MISSING) => {
            user::write(b"New file\n")?;
        }
        Err(e) => return Err(e),
    }
    user::write(b"Text (Enter saves, Ctrl+C cancels)> ")?;
    let mut n = 0;
    loop {
        match user::key(true)? {
            Some(b'\n') => break,
            Some(8 | 127) if n != 0 => {
                n -= 1;
                user::write(&[8])?;
            }
            Some(b @ b' '..=b'~') => {
                if n == buffer.len() {
                    // Consume the whole overlong line before returning to the shell.
                    while user::key(true)? != Some(b'\n') {}
                    return Err(error::TOO_BIG);
                }
                buffer[n] = b;
                n += 1;
                user::write(&[b])?;
            }
            _ => {}
        }
    }
    user::write(b"\n")?;
    user::save(path, &buffer[..n])?;
    let saved = user::read(path, buffer)?;
    user::write(b"Saved: ")?;
    user::write(&buffer[..saved])?;
    user::write(b"\n")?;
    Ok(())
}

fn main(args: Args) -> u8 {
    let path = args.get(1).unwrap_or(b"data/note.txt");
    if args.get(2).is_some() || !path.starts_with(b"data/") {
        let _ = user::write(b"usage: run note.elf [data/name]\n");
        return 2;
    }
    // Reuse half of the existing 8 KiB stack for this single-line editor.
    let result = edit(path, &mut [0; PAGE]);
    if result.is_err() {
        let _ = user::write(b"\nCould not edit file\n");
        return 1;
    }
    0
}
