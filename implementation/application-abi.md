# Aunivra i686 applications

The expanded kernel runs a terminal owner and child programs that fit in RAM in ring 3. Put OS policy, commands and editors in these programs. The kernel provides process replacement, memory, input, output, storage and time. There is no fixed runtime limit.

## Make a first program

Create `crates/tiny-abi/src/bin/init.rs` with the following contents.

```rust
#![no_std]
#![no_main]

use aunivra_tiny_abi::{entry, user::{self, Args}};
entry!(main);

fn main(_: Args) -> u8 {
    let _ = user::write(b"Starting my OS\n");
    let _ = user::exec(b"hello.elf from init");
    1
}
```

From the repository root in PowerShell, run

```powershell
.\scripts\build-tiny.ps1 -Expanded -Features init
.\scripts\run-tiny.ps1 -Expanded
```

The kernel prints its banner, runs `init.elf` and then hands control to `hello.elf`. Expect `Starting my OS` and `Hello from init!`. When the final program exits, the kernel prompt returns. A missing or invalid `init.elf`, application fault or Ctrl+C also returns control to the prompt. For an interactive OS, let `main` keep reading keys and running its own loop.

For automatic startup without the speaker and network drivers, use `.\scripts\build-tiny.ps1 -Features init`.

The standard `.\scripts\build.ps1` build omits automatic startup. You can still use `run init.elf`. Each standalone `NAME.rs` under [src/bin](../crates/tiny-abi/src/bin/) becomes `name.elf` in the boot archive. Use short lowercase ASCII names. The packer selects files from sources so removing a source and rebuilding also removes its boot entry. A rebuild preserves `local/aunivra-data.img`.

Use [hello.rs](../crates/tiny-abi/src/bin/hello.rs) for arguments, [note.rs](../crates/tiny-abi/src/bin/note.rs) for interactive input and file updates, and [verify.rs](../crates/tiny-abi/src/bin/verify.rs) for a read-only diagnostic. The [Rust API](../crates/tiny-abi/src/user.rs) uses `core` and has no allocator or runtime dependency.

## Arguments and lifetime

`run hello.elf Blue Moon` supplies three arguments. `args.get(0)` is `hello.elf`, `args.get(1)` is `Blue` and `args.get(2)` is `Moon`. Each argument is a byte slice. At most 12 space-separated tokens including the executable name are accepted. Use one space after `run`. Quotes have no special meaning. The shell line including `run ` fits in 96 bytes. `exec` accepts a command of up to 96 bytes without the `run ` prefix.

An application returns a `u8` status. Zero returns quietly. The prompt reports nonzero status and fault vectors. The SDK exits with status 101 on panic. Ctrl+C is reserved by the kernel, including during a sleep or a busy loop. The timer still interrupts a program that makes no system calls. The kernel polls input between calls and on timer ticks. A blocked application can queue 32 input bytes. Overflow cancels it and discards the rest of that line.

`exec` replaces the caller and never returns on success. The kernel checks the name, existence and command bytes before giving up the old process. A later load failure, including a malformed ELF or excess arguments, ends just the calling process. If the terminal owner terminates, the kernel releases its children too.

## System calls, ABI v1

The SDK invokes `int 0x30`. Put the call number in EAX. Pass up to four arguments in ECX, EDX, EDI and EBX, in that order. The return value replaces EAX. Other general registers are preserved. Values are 32 bits and sizes are byte counts. Input strings use an address and a length, with no terminator. Output buffers must be writable. Each nonempty range must fit entirely in the application's text, data or stack mapping. A zero-length range ignores its pointer.

| EAX | Call | Arguments in order | Success |
| ---: | --- | --- | --- |
| 0 | `EXIT` | status | Ends this task. The low byte is the exit code |
| 1 | `WRITE` | bytes, length | Count written, up to 4,096. Printable ASCII, LF, form feed (clear) and backspace are supported |
| 2 | `KEY` | wait | Key byte, or zero if polling with wait = 0 and the queue is empty. Enter yields LF |
| 3 | `READ` | path, length, output, capacity | Reads the entire file and returns its size |
| 4 | `SAVE` | path, length, bytes, count | Creates or replaces a data file and returns its size |
| 5 | `REMOVE` | path, length | Deletes a data file and returns zero |
| 6 | `LIST` | directory, length, output, capacity | Returns the byte count of LF-terminated names |
| 7 | `PAGES` | count | Sets the total number of extra 4 KiB pages and returns the start address of that area |
| 8 | `TICKS` | — | Raw unsigned 100 Hz tick counter. Use wrapping subtraction |
| 9 | `SLEEP` | ticks | Returns zero after 0 to 2,147,483,647 ticks |
| 10 | `EXEC` | command, length | Replaces this task with another ELF |
| 11 | `SPAWN` | command, length | Starts a child ELF and returns a positive, reusable task ID |
| 12 | `SEND` | ID, key | Queues a nonzero byte for the child. Returns zero |
| 13 | `RECEIVE` | ID, unused, output, capacity | Drains a child's output. Zero means no bytes available |
| 14 | `CLOSE` | ID | Terminates that child and releases its pages. Returns zero |

### Managing live applications

The terminal owner can call `user::spawn(b"note.elf data/draft")`. Keep the returned ID, forward input with `send` and drain **every** child with `receive` even while hidden. A child waiting on a write sleeps until the manager drains that buffer. This avoids allocating a screen or output queue per process. A pending input byte makes `send` return `FULL`. Retry after draining output. A terminated child's ID returns `MISSING` until reused. Discard stale IDs. Only the owner may manage slots. There is no nested spawning. An owner that replaces itself with `exec` retains its children.

Every 10 ms the timer can preempt user code. Each system call also gives other runnable tasks a turn. Sleeping tasks and tasks awaiting input or output do not consume a time slice. Kernel operations finish synchronously, so slow disk or console I/O can still delay the whole group. The owner decides which child to focus or close. Ctrl+C terminates the group. The demo uses Tab (9), Ctrl+N (14) and Esc (27). See [desk.rs](../crates/tiny-abi/src/bin/desk.rs).

All tasks share a RAM-sized pool of 4 KiB pages (20 at 128 KiB). Each ELF needs two stack pages, at least one text page and room for its data. Each region needs contiguous physical pages. Allocation can return `FULL` even when some pages are free. The virtual addresses below stay fixed across switches and resizing.

Except for `TICKS`, a negative result indicates failure. Ignore output buffer contents on error. The [shared definitions](../crates/tiny-abi/src/lib.rs) assign `-1` invalid argument, `-2` invalid pointer, `-3` missing file, `-4` I/O error, `-5` no free slot or page, `-6` read-only volume, `-7` size limit, `-8` corrupt volume, `-9` unknown call, `-10` missing device and `-11` device timeout.

The root directory accepts `""` or `"/"` for listing and bare names for opening files. The writable directory is `data` or `data/` for listing and `data/NAME` for file operations. Names are case-insensitive, 1–32 ASCII letters, digits, dots, dashes or underscores, with no leading dot. Use the lowercase `data/` prefix and `.elf` suffix. The longest path is 37 bytes. `SAVE` can contain arbitrary binary bytes and accepts up to 4,096 bytes. Saving zero bytes truncates a file. All programs have access to the same data files.

## Executable format and memory

Use the [application linker script](../crates/tiny-abi/user.ld) and the repository's i686 target. The loader accepts static little-endian ELF32 `ET_EXEC` for `EM_386`. A 52-byte file header is immediately followed by one or two 32-byte `PT_LOAD` headers in file order. Segments must fit in the file without overlapping headers or each other. Alignment must be 0, 1 or a power of two with matching address and offset remainders.

| Region | Address range, end excluded | Use |
| --- | --- | --- |
| Required RX | `0xc000..0x10000` | Up to 16 KiB of text and constants. Entry must point inside file-backed text |
| Optional RW | `0x10000..0x18000` | Up to 32 KiB of initialized data, BSS and extra pages combined |
| Guard | `0x18000..0x19000` | Unmapped |
| Stack | `0x19000..0x1b000` | 8 KiB, grows downward. The top 260 bytes contain the entry frame and arguments |

Each segment starts at the exact lower address shown. `p_filesz` may be smaller than `p_memsz`. The remainder is zeroed. There is no dynamic linker, relocation service or floating-point context. The page hardware used here lacks NX. Text is read-only and writable pages can still execute. Use trusted binaries.

The initial i386 cdecl stack contains a null return address, `argc` and `argv`. `argv` points to NUL-terminated argument strings and ends in a null pointer. The SDK's `entry!` supplies `_start` and handles exit. Handwritten entry points must invoke `EXIT` instead of returning.

`user::pages(n)` sets an absolute count after page-rounded static data and BSS. It leaves retained pages intact and clears new pages. `pages(0)` releases all extra pages. Drop references to released storage before shrinking. Requesting more space than fits leaves the current allocation unchanged. On termination the kernel clears application pages and page tables.

The legacy `hello.bin` example uses a separate compatibility path. Its one 4 KiB writable executable page starts at `0x8000`. A flat image may occupy 1–3,840 bytes and takes no arguments. Its only interrupt call exits with an optional message at EAX of length EDX, up to 256 bytes. Use ELF for new applications.
