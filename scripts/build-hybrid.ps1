param([switch]$TestException, [switch]$TestExceptionError, [switch]$TestDoubleFault, [switch]$TestUnexpectedIrq, [switch]$TestInput, [switch]$TestGraphics, [switch]$TestAllocator, [switch]$TestUserFault, [switch]$TestUserIsolation, [switch]$TestUserCodeWrite, [switch]$TestUserBadElf, [switch]$TestUserTruncated, [switch]$TestUserOversized, [switch]$TestUserFileMissing, [string]$UserElf)
$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

& (Join-Path $PSScriptRoot 'build-bios.ps1') -TestException:$TestException -TestExceptionError:$TestExceptionError -TestInput:$TestInput -TestDoubleFault:$TestDoubleFault -TestUnexpectedIrq:$TestUnexpectedIrq -TestGraphics:$TestGraphics -TestAllocator:$TestAllocator
if ($LASTEXITCODE -ne 0) { throw 'BIOS build failed.' }

& (Join-Path $PSScriptRoot 'build.ps1') -Full -TestException:$TestException -TestExceptionError:$TestExceptionError -TestInput:$TestInput -TestDoubleFault:$TestDoubleFault -TestUnexpectedIrq:$TestUnexpectedIrq -TestGraphics:$TestGraphics -TestAllocator:$TestAllocator
if ($LASTEXITCODE -ne 0) { throw 'UEFI build failed.' }

cargo rustc --release -p aunivra-user-shell --target x86_64-unknown-none -- -C relocation-model=static -C link-arg=-Tcrates/user-shell/linker.ld
if ($LASTEXITCODE -ne 0) { throw 'User shell build failed.' }

cargo rustc --release -p aunivra-net-tools --target x86_64-unknown-none -- -C relocation-model=static -C link-arg=-Tcrates/user-shell/linker.ld
if ($LASTEXITCODE -ne 0) { throw 'Network tools build failed.' }

$image = Join-Path $repo 'build/aunivra-hybrid.img'
if ($TestException) { $image = Join-Path $repo 'build/aunivra-hybrid-exception.img' }
if ($TestExceptionError) { $image = Join-Path $repo 'build/aunivra-hybrid-exception-error.img' }
if ($TestDoubleFault) { $image = Join-Path $repo 'build/aunivra-hybrid-double-fault.img' }
if ($TestUnexpectedIrq) { $image = Join-Path $repo 'build/aunivra-hybrid-unexpected-irq.img' }
if ($TestInput) { $image = Join-Path $repo 'build/aunivra-hybrid-input.img' }
if ($TestGraphics) { $image = Join-Path $repo 'build/aunivra-hybrid-graphics.img' }
if ($TestAllocator) { $image = Join-Path $repo 'build/aunivra-hybrid-allocator.img' }
if ($TestUserFault) { $image = Join-Path $repo 'build/aunivra-hybrid-user-fault.img' }
if ($TestUserIsolation) { $image = Join-Path $repo 'build/aunivra-hybrid-user-isolation.img' }
if ($TestUserCodeWrite) { $image = Join-Path $repo 'build/aunivra-hybrid-user-code-write.img' }
if ($TestUserBadElf) { $image = Join-Path $repo 'build/aunivra-hybrid-user-bad-elf.img' }
if ($TestUserTruncated) { $image = Join-Path $repo 'build/aunivra-hybrid-user-truncated.img' }
if ($TestUserOversized) { $image = Join-Path $repo 'build/aunivra-hybrid-user-oversized.img' }
if ($TestUserFileMissing) { $image = Join-Path $repo 'build/aunivra-hybrid-user-missing.img' }
if ($UserElf) {
    if (-not (Test-Path -LiteralPath $UserElf)) { throw "User ELF not found: $UserElf" }
    Copy-Item -LiteralPath $UserElf -Destination 'build/INIT.ELF' -Force
} else {
    $userArgs = @('--output', 'build/INIT.ELF')
    if ($TestUserFault) { $userArgs += '--fault' }
    if ($TestUserIsolation) { $userArgs += '--kernel-read' }
    if ($TestUserCodeWrite) { $userArgs += '--code-write' }
    if ($TestUserBadElf) { $userArgs += '--bad-magic' }
    if ($TestUserTruncated) { $userArgs += '--truncated' }
    if ($TestUserOversized) { $userArgs += '--oversized' }
    python scripts/make-user-elf.py @userArgs
    if ($LASTEXITCODE -ne 0) { throw 'User ELF generation failed.' }
}
$userPackArgs = @('--user-elf', 'build/INIT.ELF')
if ($TestUserFileMissing) { $userPackArgs = @('--omit-user') }
python scripts/pack-hybrid.py `
    --loader target/x86_64-unknown-none/release/aunivra-loader-bios `
    --kernel64 target/x86_64-unknown-none/release/aunivra-kernel `
    --kernel32 target/i686-aunivra/release/aunivra-kernel `
    --uefi-loader target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi `
    --kernel-elf target/x86_64-unknown-none/release/aunivra-kernel `
    --extra-file SHELL.ELF=target/x86_64-unknown-none/release/aunivra-user-shell `
    --extra-file NET.ELF=target/x86_64-unknown-none/release/aunivra-net `
    @userPackArgs `
    --output $image
if ($LASTEXITCODE -ne 0) { throw 'Hybrid disk image packing failed.' }

Get-Item -LiteralPath $image | ForEach-Object {
    '{0,8} bytes  {1}' -f $_.Length, $_.FullName
}
