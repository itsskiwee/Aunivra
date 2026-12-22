# x86-64 syscall reference

ABI v1 uses `int 0x80`. The number is in `rax`, followed by arguments in `rdi`,
`rsi`, `rdx` and `r10`. The result is in `rax`. Unless stated otherwise,
`u64::MAX` indicates failure and zero indicates success. Pointers refer to the
calling process. The kernel validates accessible ranges. Unused arguments can
be zero. See the [SDK](../crates/user-sdk/src/lib.rs) for typed wrappers.

| Number | Arguments | Result |
| --- | --- | --- |
| 0 | exit status | Terminates the process |
| 1 | buffer, length up to 1024 | Writes to the legacy console and serial |
| 2 | `InputEvent` output pointer | 0 for an event, 1 when empty |
| 3, 4 | boot path, length, output, capacity in `rcx` | Bytes listed or read, up to 2048 |
| 5 | boot path, length | 0 for directory, 1 for file |
| 6, 7 | none | Clear console or erase one character |
| 8 | boot path, length | Run and wait for child status |
| 9, 10 | none, or ticks for sleep | Yield or sleep at nominally 100 ticks per second |
| 11, 12 | boot path and length, or child PID | Spawn returns PID, wait returns status |
| 13–15 | entry and argument, exit status, or thread ID | Create returns ID, exit ends thread, join returns status |
| 16 | selector 0, 1 or 2 | Process, thread or parent ID |
| 17 | priority 0–7 | Set current thread priority |
| 18 | kind 0 for mutex or 1 for semaphore, initial count | Synchronization object ID |
| 19–21 | object ID | Acquire, release or close the object |
| 22 | `Statistics` output pointer | Write system scheduling statistics |
| 23 | CPU mask | Set affinity, currently only mask 1 |
| 24, 25 | slice ticks, or none | Set slice, or read current tick count |
| 26 | destination PID, buffer, length up to 64 | Send a message |
| 27 | output buffer, capacity up to 64 | Receive bytes, sender PID returned in `rdx` |
| 28 | thread ID | Wake a sleeping thread in the same process |
| 29, 30 | priority 0–7, or none | Set process priority, or return ABI version |
| 31 | length, flags | Reserve memory and return address. Bit 0 permits writes, bit 1 shares across fork |
| 32 | page-aligned address, length | Release anonymous pages |
| 33 | none | Fork returns child PID to parent and zero to child |
| 34, 35 | descriptor, buffer, length | Read or write up to 1024 bytes |
| 36 | pointer to two `u64` outputs | Create pipe read and write descriptors |
| 37 | descriptor | Close descriptor |
| 38 | descriptor, target or `u64::MAX` | Duplicate to target or first free descriptor |
| 39, 40 | boot path, length, startup blob, blob length | Spawn or replace with static ELF |
| 41 | path, length, open flags, mode | Open returns descriptor |
| 42 | descriptor, signed offset, origin 0–2 | Seek returns resulting offset |
| 43, 44 | path, length, mode or directory flag | Create directory or remove entry |
| 45 | path, length, `FileStat` output pointer | Read file metadata |
| 46, 47 | path, length, mode or output pointer, optional capacity | Change mode or list names. Listing returns byte count |
| 48, 49 | none, or UID | Read or change process identity |
| 50 | none | Synchronize the mounted data volume |
| 51, 52 | device index and `PciDevice` pointer, or none | Read device or count devices |
| 53 | address family 2, type 1 or 2 | Create TCP or UDP descriptor |
| 54 | descriptor, IPv4 address, port | Bind socket |
| 55 | descriptor, data, length, packed destination | Send bytes |
| 56 | descriptor, output, capacity, optional `Endpoint` pointer | Receive bytes or fail when unavailable |
| 57 | IPv4 address | Request ICMP echo |
| 58, 59 | output, length up to 256, or none | Read hardware random bytes or feature flags |
| 60–63 | descriptor, address and port for connect, backlog for listen | Connect, listen, accept or shut down TCP. Accept returns a descriptor |
| 64, 65 | output structure pointer | Read block-cache or memory-pressure statistics |
| 66–68 | pointer to three `u32` IPv4 values, MAC output pointer, or socket descriptor | Configure interface, read MAC or inspect socket state |
| 69, 70 | none | Monotonic nanoseconds or clock resolution |
| 71 | resource, value, operation 0 or 1 | Query or set a process limit |
| 72, 74 | statistics output pointer, or path, length, `FileTimes` output pointer | Read process statistics or file times |
| 73 | write permission 0 or 1 | Commit one 2 MiB page and return its address |
| 75 | none | Unix nanoseconds, or failure if the RTC was unavailable |
| 76 | page-aligned address, length, access 0, 1 or 3 | Change anonymous page protection |
| 77 | `PollFd` array, count up to 64 | Return number of descriptors with events |
| 78 | readable file descriptor, page-aligned byte offset, length | Reserve a private read-only file view and return its address |
| 79, 80 | none, or GID | Read or change the process group ID |
| 81 | sequence, `SecurityEvent` output pointer | Read one audit event as privileged root. Returns the next sequence, 0 when empty, or failure |
| 82, 83 | path, length, optional GID | Read or change a file group |
| 84 | low and high 64-bit syscall masks | Irreversibly reduce the process syscall filter |
| 85, 86 | capability mask, or none | Irreversibly reduce or read process capabilities |
| 87 | `NetworkStatistics` output pointer | Read cumulative Ethernet packet, byte and drop counters. Fails without an interface |
| 88 | readable file descriptor, page-aligned offset, length | Reserve a shared immutable file view |
| 89 | output pointer to two `u64` values | Read live shared file pages and cumulative cache hits |
| 90 | trace mask | Privileged. Start a fresh trace with bits 1 (syscalls) and 2 (dispatch), or stop with 0 |
| 91 | sequence, `TraceEvent` output pointer | Privileged. Read the next retained event, or return 0 when empty |
| 92 | output pointer to four `u64` values | Read timer, keyboard, mouse and NMI interrupt counts |
| 93 | IPv4 address | Start an ICMP echo and return a process-owned ticket |
| 94 | ticket | Return 0 while pending, elapsed nanoseconds plus 1 on success, or failure |
| 95, 96 | descriptor, `IoVector` array, count up to 16 | Read or write vectors of up to 1024 bytes each |
| 97 | path, length, output pointer to four `u64` values | Read shared VFS capacity in bytes and node slots, total then used |
| 98 | none | Privileged in-memory VFS consistency check. Returns 0 when consistent |
| 99 | `NetworkDiagnostics` output pointer | Read interface configuration and network resource counts |

Capacity includes open unlinked files. The consistency check requires root and
the audit capability and checks in-memory metadata. Persistent snapshots have
separate mount validation.

An `IoVector` contains a 64-bit address and 64-bit length. A transfer can
return a short count. A blocked first vector waits for I/O and returns its count.

Trace records contain sequence, tick, kind, process ID and a value. The value is
the syscall number or dispatched thread ID. The ring retains 128 records. Trace
control and reading require root with the audit capability. Echo tickets expire
after three seconds and are released when their owner exits.

Paths use explicit byte lengths and absolute ASCII names. Modern VFS paths are
limited to 255 bytes and components to 63 bytes. Boot paths used for program
execution must be shorter than 128 bytes. Open flags are `READ=1`, `WRITE=2`,
`CREATE=4`, `TRUNCATE=8` and `EXCLUSIVE=16`. Seek origins are start, current
position and end. File metadata and statistics layouts are defined in the SDK.
The startup blob begins with little-endian 16-bit argument and environment
counts, followed by NUL-terminated strings. It is limited to 4096 bytes.

IPv4 values use numeric host order. A packed destination is the address shifted
left by 16 bits with the port in the low 16 bits. Socket calls are nonblocking.
The resource selectors are virtual bytes, live threads and unreaped children.
Only root with the resource capability can raise a limit. A process cannot set
a limit below current usage. Identity changes require root and the identity
capability. Dropping the UID clears capabilities.

The filter and capability masks are inherited by children. Bit zero of the
syscall mask must remain set for process exit. Capability bits identify
identity changes (1), network configuration (2), audit access (4) and
resource-limit increases (8). The SDK defines these constants and the audit
record layout. Event kinds are boot (0), invalid syscall (1), denied permission
(2), invalid user buffer (3), user fault (4) and invalid return (5).

Polling is nonblocking and does not consume data. `PollFd` contains a `u64`
descriptor, `u16` requested events, `u16` returned events and a zeroed `u32`
reserved field. Request read or write. Error, hangup and invalid-descriptor events
are returned independently of the requested events. Use the SDK constants for
the bit values. A caller can sleep or yield between polls.

`NetworkStatistics` contains six consecutive `u64` counters. Receive counts cover
frames delivered by the driver, and receive drops count frames rejected or left
unhandled by the network stack. Transmit drops count failed driver submissions.
Byte counts use the frame length supplied to or returned by the driver. Counters
are cumulative since boot and may wrap. `NET.ELF stats` displays them.
