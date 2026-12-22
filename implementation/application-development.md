# Application development

The x86-64 Rust SDK is in [user-sdk](../crates/user-sdk/src/lib.rs). Programs
use the versioned syscall ABI and static ELF loading. See the
[ABI reference](x86-64-abi.md) for arguments and limits. The i686 profile uses
its own [application ABI](application-abi.md).

The [scheduler test](../crates/scheduler-test/src/main.rs) demonstrates process
creation, memory mapping, file access, IPC and synchronization. The user shell is
in [user-shell](../crates/user-shell/src/main.rs). The network tools demonstrate
DHCP and DNS using the SDK.

Build a freestanding x86-64 application with the same linker script used by the
shell. For example, the repository shell is built with

```powershell
cargo rustc --release -p aunivra-user-shell --target x86_64-unknown-none -- -C relocation-model=static -C link-arg=-Tcrates/user-shell/linker.ld
```

Use `scripts/pack-hybrid.py` with `--extra-file NAME.ELF=PATH` to add an ELF to
the boot volume. Run it from the shell using `run /AUNIVRA/NAME.ELF`. The
`--extra-file` name must fit the FAT short-name format. The
[hybrid build script](../scripts/build-hybrid.ps1) supplies the required loader
and kernel paths. Use the freestanding [C headers](../crates/libc/include) and
`python scripts/build-libc.py` for the limited C library. Its test is
`python scripts/check-libc.py`.
