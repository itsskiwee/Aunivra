//! Live text windows. Input focus and output history belong to userspace.
#![no_std]
#![no_main]

use aunivra_tiny_abi::{
    PAGE, entry, error,
    user::{self, Args},
};
entry!(main);

#[derive(Clone, Copy)]
struct Window {
    id: usize,
    tail: [u8; 96],
    len: usize,
}

fn number(mut n: usize, buf: &mut [u8; 10]) -> &[u8] {
    let mut start = buf.len();
    loop {
        start -= 1;
        buf[start] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            return &buf[start..];
        }
    }
}

// Grow the preview table by page. No references survive a resize.
// A zeroed Window is vacant. All its fields accept zero bits.
unsafe fn windows(n: usize) -> Option<&'static mut [Window]> {
    let pages = (n * core::mem::size_of::<Window>()).div_ceil(PAGE);
    unsafe {
        let ptr = user::pages(pages).ok()?;
        Some(core::slice::from_raw_parts_mut(ptr.cast(), n))
    }
}

impl Window {
    fn open(&mut self, i: usize) -> bool {
        let mut line = *b"note.elf data/0000000000.txt";
        let mut buf = [0; 10];
        let digits = number(i + 1, &mut buf);
        let end = 14 + digits.len();
        line[14..end].copy_from_slice(digits);
        line[end..end + 4].copy_from_slice(b".txt");
        let Ok(id) = user::spawn(&line[..end + 4]) else {
            return false;
        };
        self.id = id;
        self.len = 0;
        true
    }

    fn record(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b == 8 {
                self.len = self.len.saturating_sub(1);
                continue;
            }
            if self.len == self.tail.len() {
                self.tail.copy_within(1.., 0);
                self.len -= 1;
            }
            self.tail[self.len] = b;
            self.len += 1;
        }
    }
}

fn print(b: &[u8]) {
    let _ = user::write(b);
}

fn main(_: Args) -> u8 {
    let Some(mut list) = (unsafe { windows(3) }) else {
        return 1;
    };
    for (i, win) in list.iter_mut().enumerate() {
        if !win.open(i) {
            print(b"Cannot open editors\n");
            return 1;
        }
    }
    let mut closing = false;
    let mut focus = 0;
    let mut redraw = true;
    let mut pending = None;
    let mut buf = [0; 96];
    loop {
        if redraw {
            if list.iter().all(|w| w.id == 0) {
                return 0;
            }
            while list[focus].id == 0 {
                focus = (focus + 1) % list.len();
            }
            print(b"\x0cAunivra | Tab switch | Ctrl+N open | Enter save | Esc discard | Ctrl+C quit\n\n");
            for (i, w) in list.iter().enumerate() {
                if w.id == 0 || i / 12 != focus / 12 {
                    continue;
                }
                print(if i == focus { b"* " } else { b"  " });
                print(number(i + 1, &mut [0; 10]));
                print(b".txt | ");
                let line = w.tail[..w.len].rsplit(|&b| b == b'\n').next().unwrap();
                print(&line[line.len().saturating_sub(56)..]);
                print(b"\n");
            }
            print(b"\nEditing data/");
            print(number(focus + 1, &mut [0; 10]));
            print(b".txt\n");
            print(&list[focus].tail[..list[focus].len]);
            redraw = false;
        }
        let mut idle = true;
        for (i, w) in list.iter_mut().enumerate() {
            if w.id == 0 {
                continue;
            }
            match user::receive(w.id, &mut buf) {
                Ok(0) => {}
                Ok(n) => {
                    w.record(&buf[..n]);
                    if i == focus {
                        print(&buf[..n]);
                    }
                    idle = false;
                }
                Err(_) => {
                    w.id = 0;
                    if i == focus {
                        redraw = true;
                        closing = false;
                        pending = None;
                    }
                }
            }
        }
        if redraw {
            continue;
        }
        if closing {
            if idle {
                let _ = user::sleep(1);
            }
            continue;
        }
        if pending.is_none() {
            pending = user::key(false).ok().flatten();
        }
        let id = list[focus].id;
        match pending.take() {
            Some(9) => {
                focus = (focus + 1) % list.len();
                redraw = true;
            }
            Some(14) => {
                let i = list.iter().position(|w| w.id == 0).unwrap_or(list.len());
                if i == list.len() {
                    let Some(more) = (unsafe { windows(i + 1) }) else {
                        print(b"\nPreview memory full\n");
                        continue;
                    };
                    list = more;
                }
                if list[i].open(i) {
                    focus = i;
                    redraw = true;
                } else {
                    print(b"\nNo room for another editor\n");
                }
            }
            Some(27) => {
                let _ = user::close(id);
            }
            Some(key) => {
                if user::send(id, key) == Err(error::FULL) {
                    pending = Some(key);
                } else if key == b'\n' {
                    closing = true;
                }
            }
            None if idle => {
                let _ = user::sleep(1);
            }
            _ => {}
        }
    }
}
