param([switch]$Full, [switch]$TestPanic, [switch]$TestException, [switch]$TestExceptionError, [switch]$TestDoubleFault, [switch]$TestUnexpectedIrq, [switch]$TestInput, [switch]$TestGraphics, [switch]$TestAllocator)
$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

# Keep the historical test switches on their original x86-64 path.
if (-not $Full -and -not ($PSBoundParameters.Keys -like 'Test*')) {
    & (Join-Path $PSScriptRoot 'build-tiny.ps1')
    & (Join-Path $PSScriptRoot 'build-tiny.ps1') -Expanded
    return
}

$kernelArgs = @('rustc', '--release', '-p', 'aunivra-kernel', '--target', 'x86_64-unknown-none')
if ($TestPanic) { $kernelArgs += @('--features', 'test-panic') }
if ($TestException) { $kernelArgs += @('--features', 'test-exception') }
if ($TestExceptionError) { $kernelArgs += @('--features', 'test-exception-error') }
if ($TestDoubleFault) { $kernelArgs += @('--features', 'test-double-fault') }
if ($TestUnexpectedIrq) { $kernelArgs += @('--features', 'test-unexpected-irq') }
if ($TestInput) { $kernelArgs += @('--features', 'test-input') }
if ($TestGraphics) { $kernelArgs += @('--features', 'test-graphics') }
if ($TestAllocator) { $kernelArgs += @('--features', 'test-allocator') }
& cargo @kernelArgs -- -C relocation-model=static -C link-arg=-Tcrates/kernel/linker.ld
if ($LASTEXITCODE -ne 0) { throw 'Kernel build failed.' }
cargo build --release -p aunivra-loader-uefi --target x86_64-unknown-uefi
if ($LASTEXITCODE -ne 0) { throw 'UEFI loader build failed.' }

$artifacts = @(
    (Join-Path $repo 'target/x86_64-unknown-none/release/aunivra-kernel'),
    (Join-Path $repo 'target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi')
)
foreach ($artifact in $artifacts) {
    if (-not (Test-Path -LiteralPath $artifact)) {
        throw "Expected build artifact was not created: $artifact"
    }
    $item = Get-Item -LiteralPath $artifact
    '{0,8} bytes  {1}' -f $item.Length, $item.FullName
}
