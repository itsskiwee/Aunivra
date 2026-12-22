//! Keyboard-driven command shell on the existing framebuffer console.

use crate::{boot_files, graphics, input};

const LINE_CAPACITY: usize = 128;
const PATH_CAPACITY: usize = 128;
const LIST_CAPACITY: usize = 2048;
const CAT_CAPACITY: usize = 2048;
const DEFAULT_HEAD_LINES: usize = 10;

pub struct Shell {
    line: [u8; LINE_CAPACITY],
    length: usize,
    cwd: [u8; PATH_CAPACITY],
    cwd_length: usize,
}

impl Shell {
    pub const fn new() -> Self {
        let mut cwd = [0; PATH_CAPACITY];
        cwd[0] = b'/';
        Self {
            line: [0; LINE_CAPACITY],
            length: 0,
            cwd,
            cwd_length: 1,
        }
    }

    pub fn start(&self) {
        self.prompt();
    }

    pub fn handle(&mut self, event: input::Event, kernel_root: u64) {
        let input::Event::Key(event) = event else {
            return;
        };
        if !event.pressed || event.extended {
            return;
        }
        match event.scan_code {
            0x1c => {
                graphics::print(format_args!("\n"));
                self.execute(kernel_root);
                self.length = 0;
                self.prompt();
            }
            0x0e if self.length != 0 => {
                self.length -= 1;
                graphics::backspace();
            }
            _ => {
                if let Some(byte) = event
                    .character
                    .filter(|byte| byte.is_ascii_graphic() || *byte == b' ')
                    && self.length + 1 < self.line.len()
                {
                    self.line[self.length] = byte;
                    self.length += 1;
                    graphics::print(format_args!("{}", byte as char));
                }
            }
        }
    }

    fn prompt(&self) {
        let path = core::str::from_utf8(&self.cwd[..self.cwd_length]).unwrap_or("/");
        graphics::print(format_args!("{}> ", path));
    }

    fn execute(&mut self, _kernel_root: u64) {
        let line = &self.line[..self.length];
        let mut words = line
            .split(|byte| *byte == b' ')
            .filter(|word| !word.is_empty());
        let Some(command) = words.next() else {
            return;
        };
        let argument = words.next();
        if command.eq_ignore_ascii_case(b"help") {
            print_help(argument);
        } else if command.eq_ignore_ascii_case(b"pwd") {
            let path = core::str::from_utf8(&self.cwd[..self.cwd_length]).unwrap_or("/");
            graphics::print(format_args!("{}\n", path));
        } else if command.eq_ignore_ascii_case(b"version") || command.eq_ignore_ascii_case(b"ver") {
            graphics::print(format_args!("Aunivra OS x86 shell\n"));
        } else if command.eq_ignore_ascii_case(b"cpu") {
            crate::cpu::report();
            crate::cpu::report_full();
            graphics::print(format_args!("CPU feature report written to COM1.\n"));
        } else if command.eq_ignore_ascii_case(b"uptime") {
            let seconds = crate::timer::ticks() / crate::timer::TICKS_PER_SECOND;
            graphics::print(format_args!(
                "up {}d {:02}:{:02}:{:02}\n",
                seconds / 86_400,
                (seconds / 3_600) % 24,
                (seconds / 60) % 60,
                seconds % 60
            ));
        } else if command.eq_ignore_ascii_case(b"echo") {
            let first_space = line
                .iter()
                .position(|byte| *byte == b' ')
                .map_or(line.len(), |i| i + 1);
            let no_newline = argument == Some(&b"-n"[..]);
            let start = if no_newline {
                line[first_space..]
                    .iter()
                    .position(|byte| *byte == b' ')
                    .map_or(line.len(), |i| first_space + i + 1)
            } else {
                first_space
            };
            let text = core::str::from_utf8(&line[start..]).unwrap_or("");
            if no_newline {
                graphics::print(format_args!("{}", text));
            } else {
                graphics::print(format_args!("{}\n", text));
            }
        } else if command.eq_ignore_ascii_case(b"ls") {
            let path = match self.command_path(argument) {
                Some(path) => path,
                None => {
                    graphics::print(format_args!("ls: invalid path\n"));
                    return;
                }
            };
            let mut output = [0u8; LIST_CAPACITY];
            let length = path_length(&path);
            match boot_files::Volume::open()
                .and_then(|volume| volume.list(&path[..length], &mut output))
            {
                Ok(length) => print_bytes(&output[..length]),
                Err(error) => print_fs_error("ls", error),
            }
        } else if command.eq_ignore_ascii_case(b"cd") {
            let path = match self.command_path(Some(argument.unwrap_or(b"/"))) {
                Some(path) => path,
                None => {
                    graphics::print(format_args!("cd: invalid path\n"));
                    return;
                }
            };
            let valid = boot_files::Volume::open()
                .and_then(|volume| volume.is_directory(&path[..path_length(&path)]));
            match valid {
                Ok(true) => {
                    self.cwd = path;
                    self.cwd_length = path_length(&path);
                }
                Ok(false) => graphics::print(format_args!("cd: not a directory\n")),
                Err(error) => print_fs_error("cd", error),
            }
        } else if command.eq_ignore_ascii_case(b"cat") {
            let numbered = argument == Some(&b"-n"[..]);
            let file_argument = if numbered { words.next() } else { argument };
            let Some(file_argument) = file_argument else {
                graphics::print(format_args!("usage: cat [-n] <file>\n"));
                return;
            };
            let Some(path) = self.command_path(Some(file_argument)) else {
                graphics::print(format_args!("cat: invalid path\n"));
                return;
            };
            let mut output = [0u8; CAT_CAPACITY];
            let length = path_length(&path);
            match boot_files::Volume::open()
                .and_then(|volume| volume.read_file(&path[..length], &mut output))
            {
                Ok(length) => {
                    if numbered {
                        print_numbered_lines(&output[..length]);
                    } else {
                        print_bytes(&output[..length]);
                    }
                    if length == 0 || output[length - 1] != b'\n' {
                        graphics::print(format_args!("\n"));
                    }
                }
                Err(error) => print_fs_error("cat", error),
            }
        } else if command.eq_ignore_ascii_case(b"head") {
            let mut count = DEFAULT_HEAD_LINES;
            let mut file_argument = argument;
            if argument == Some(&b"-n"[..]) {
                let Some(count_argument) = words.next() else {
                    graphics::print(format_args!("usage: head [-n lines] <file>\n"));
                    return;
                };
                let Some(parsed) = parse_decimal(count_argument) else {
                    graphics::print(format_args!("head: invalid line count\n"));
                    return;
                };
                count = parsed.min(256);
                file_argument = words.next();
            }
            let Some(file_argument) = file_argument else {
                graphics::print(format_args!("usage: head [-n lines] <file>\n"));
                return;
            };
            let Some(path) = self.command_path(Some(file_argument)) else {
                graphics::print(format_args!("head: invalid path\n"));
                return;
            };
            let mut output = [0u8; CAT_CAPACITY];
            match boot_files::Volume::open()
                .and_then(|volume| volume.read_file(&path[..path_length(&path)], &mut output))
            {
                Ok(length) => {
                    let end = output[..length]
                        .iter()
                        .enumerate()
                        .filter(|(_, byte)| **byte == b'\n')
                        .nth(count.saturating_sub(1))
                        .map_or(length, |(index, _)| index + 1);
                    print_bytes(&output[..end]);
                    if end != 0 && output[end - 1] != b'\n' {
                        graphics::print(format_args!("\n"));
                    }
                }
                Err(error) => print_fs_error("head", error),
            }
        } else if command.eq_ignore_ascii_case(b"wc") {
            let Some(file_argument) = argument else {
                graphics::print(format_args!("usage: wc <file>\n"));
                return;
            };
            let Some(path) = self.command_path(Some(file_argument)) else {
                graphics::print(format_args!("wc: invalid path\n"));
                return;
            };
            let mut output = [0u8; CAT_CAPACITY];
            match boot_files::Volume::open()
                .and_then(|volume| volume.read_file(&path[..path_length(&path)], &mut output))
            {
                Ok(length) => {
                    let lines = output[..length]
                        .iter()
                        .filter(|byte| **byte == b'\n')
                        .count();
                    let mut word_count = 0usize;
                    let mut in_word = false;
                    for byte in &output[..length] {
                        if byte.is_ascii_whitespace() {
                            in_word = false;
                        } else if !in_word {
                            word_count += 1;
                            in_word = true;
                        }
                    }
                    graphics::print(format_args!(
                        "{} lines  {} words  {} bytes\n",
                        lines, word_count, length
                    ));
                }
                Err(error) => print_fs_error("wc", error),
            }
        } else if command.eq_ignore_ascii_case(b"run") {
            #[cfg(target_arch = "x86_64")]
            self.run_program(argument, _kernel_root);
            #[cfg(not(target_arch = "x86_64"))]
            graphics::print(format_args!("run: user programs require x86-64\n"));
        } else if command.eq_ignore_ascii_case(b"exit") {
            graphics::print(format_args!("exit: the kernel shell stays active\n"));
        } else if command.eq_ignore_ascii_case(b"clear") {
            graphics::clear_console();
        } else {
            graphics::print(format_args!(
                "{}: command not found\n",
                core::str::from_utf8(command).unwrap_or("?")
            ));
        }
    }

    fn command_path(&self, argument: Option<&[u8]>) -> Option<[u8; PATH_CAPACITY]> {
        let target = argument.unwrap_or(b".");
        let absolute = target.first() == Some(&b'/');
        let mut path = [0u8; PATH_CAPACITY];
        let mut length = 1;
        path[0] = b'/';
        if !absolute && self.cwd_length > 1 {
            path[1..self.cwd_length].copy_from_slice(&self.cwd[1..self.cwd_length]);
            length = self.cwd_length;
        }
        for part in target.split(|byte| *byte == b'/') {
            if part.is_empty() || part == b"." {
                continue;
            }
            if part == b".." {
                if length > 1 {
                    while length > 1 && path[length - 1] != b'/' {
                        length -= 1;
                    }
                    if length > 1 {
                        length -= 1;
                    }
                }
                path[length] = 0;
                continue;
            }
            if part.len() > 12 || !part.is_ascii() {
                return None;
            }
            if length > 1 {
                if length >= PATH_CAPACITY - 1 {
                    return None;
                }
                path[length] = b'/';
                length += 1;
            }
            let end = length.checked_add(part.len())?;
            if end >= PATH_CAPACITY {
                return None;
            }
            path[length..end].copy_from_slice(part);
            length = end;
            path[length] = 0;
        }
        Some(path)
    }

    #[cfg(target_arch = "x86_64")]
    fn run_program(&self, argument: Option<&[u8]>, kernel_root: u64) {
        let image = if let Some(argument) = argument {
            let Some(path) = self.command_path(Some(argument)) else {
                graphics::print(format_args!("run: invalid path\n"));
                return;
            };
            boot_files::load_program(&path[..path_length(&path)]).map(alloc::borrow::Cow::Owned)
        } else {
            boot_files::cached_init().map(alloc::borrow::Cow::Borrowed).ok_or(boot_files::Error::NotFound)
        };
        match image {
            Ok(image) => {
                if !crate::process::run(&image, kernel_root) {
                    graphics::print(format_args!("run: invalid or unsupported ELF\n"));
                } else if crate::process::take_interrupted() {
                    graphics::print(format_args!("^C: process interrupted\n"));
                } else {
                    graphics::print(format_args!("[program exited]\n"));
                }
            }
            Err(error) => print_fs_error("run", error),
        }
    }
}

fn path_length(path: &[u8; PATH_CAPACITY]) -> usize {
    path.iter()
        .position(|byte| *byte == 0)
        .unwrap_or(path.len())
}

fn print_bytes(bytes: &[u8]) {
    let mut printable = [0u8; CAT_CAPACITY];
    for (target, source) in printable.iter_mut().zip(bytes.iter().copied()) {
        *target = if source == b'\n'
            || source == b'\r'
            || source == b'\t'
            || (source.is_ascii_graphic() || source == b' ')
        {
            source
        } else {
            b'.'
        };
    }
    if let Ok(text) = core::str::from_utf8(&printable[..bytes.len()]) {
        graphics::print(format_args!("{}", text));
    }
}

fn print_numbered_lines(bytes: &[u8]) {
    let mut line_number = 1usize;
    let mut start = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            graphics::print(format_args!("{:>4}  ", line_number));
            print_bytes(&bytes[start..=index]);
            line_number += 1;
            start = index + 1;
        }
    }
    if start < bytes.len() {
        graphics::print(format_args!("{:>4}  ", line_number));
        print_bytes(&bytes[start..]);
    }
}

fn parse_decimal(bytes: &[u8]) -> Option<usize> {
    if bytes.is_empty() {
        return None;
    }
    bytes.iter().try_fold(0usize, |value, byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        value
            .checked_mul(10)?
            .checked_add(usize::from(*byte - b'0'))
    })
}

fn print_help(command: Option<&[u8]>) {
    match command {
        Some(name) if name.eq_ignore_ascii_case(b"ls") => {
            graphics::print(format_args!(
                "ls [path]  list a directory; directories end in /\n"
            ));
        }
        Some(name) if name.eq_ignore_ascii_case(b"cat") => {
            graphics::print(format_args!(
                "cat [-n] <file>  display a file; -n numbers lines\n"
            ));
        }
        Some(name) if name.eq_ignore_ascii_case(b"head") => {
            graphics::print(format_args!(
                "head [-n lines] <file>  show the first 10 lines by default\n"
            ));
        }
        Some(name) if name.eq_ignore_ascii_case(b"wc") => {
            graphics::print(format_args!(
                "wc <file>  count lines, words, and bytes (up to 2 KiB)\n"
            ));
        }
        Some(name) if name.eq_ignore_ascii_case(b"echo") => {
            graphics::print(format_args!(
                "echo [-n] <text>  print text; -n omits the final newline\n"
            ));
        }
        Some(name) if name.eq_ignore_ascii_case(b"run") => {
            graphics::print(format_args!(
                "run [program]  load and run a user ELF program\n"
            ));
        }
        Some(name) if name.eq_ignore_ascii_case(b"uptime") => {
            graphics::print(format_args!(
                "uptime  show time since the kernel timer started\n"
            ));
        }
        Some(name) if name.eq_ignore_ascii_case(b"cpu") => {
            graphics::print(format_args!("cpu  write the CPU feature report to COM1\n"));
        }
        Some(_) => graphics::print(format_args!("help: no help for that command\n")),
        None => graphics::print(format_args!(
            "Commands: help [command], ls [path], cd [path], pwd, cat [-n] <file>,\n\
             head [-n lines] <file>, wc <file>, run [program], echo [-n] <text>,\n\
             uptime, version, cpu, clear\n\
             Filesystem commands are read-only. Use help <command> for details.\n"
        )),
    }
}

fn print_fs_error(command: &str, error: boot_files::Error) {
    let message = match error {
        boot_files::Error::Io => "disk read failed",
        boot_files::Error::InvalidVolume => "unsupported or invalid FAT16 volume",
        boot_files::Error::InvalidPath => "invalid 8.3 path",
        boot_files::Error::NotFound => "path not found",
        boot_files::Error::NotDirectory => "not a directory",
        boot_files::Error::IsDirectory => "is a directory",
        boot_files::Error::TooLarge => "output exceeds command limit",
        boot_files::Error::Corrupt => "invalid FAT chain",
    };
    graphics::print(format_args!("{}: {}\n", command, message));
}
