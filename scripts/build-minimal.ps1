$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

# Build the bootloaders, legacy kernel and userspace programs as usual.
& (Join-Path $PSScriptRoot 'build-hybrid.ps1')
if ($LASTEXITCODE -ne 0) { throw 'Hybrid build failed.' }

# Keep the minimal x86-64 kernel separate from the normal build artifacts.
$target = Join-Path $repo 'build/minimal-target'
cargo rustc --release --no-default-features -p aunivra-kernel --target x86_64-unknown-none --target-dir $target -- -C relocation-model=static -C link-arg=-Tcrates/kernel/linker.ld
if ($LASTEXITCODE -ne 0) { throw 'Minimal kernel build failed.' }
$kernel = Join-Path $target 'x86_64-unknown-none/release/aunivra-kernel'
$release = 'target/x86_64-unknown-none/release'
python scripts/pack-hybrid.py `
    --loader "$release/aunivra-loader-bios" `
    --kernel64 $kernel `
    --kernel32 target/i686-aunivra/release/aunivra-kernel `
    --uefi-loader target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi `
    --kernel-elf $kernel `
    --user-elf build/INIT.ELF `
    --extra-file "SHELL.ELF=$release/aunivra-user-shell" `
    --extra-file "NET.ELF=$release/aunivra-net" `
    --output build/aunivra-minimal.img
if ($LASTEXITCODE -ne 0) { throw 'Minimal image packing failed.' }
