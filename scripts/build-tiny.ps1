param([string[]]$Features = @(), [string]$Linker = '')

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

$nightly = 'nightly-2026-11-17-x86_64-pc-windows-gnu'
rustup run $nightly rustc --version *> $null
if ($LASTEXITCODE -ne 0) { throw "Install the pinned i686 toolchain: rustup toolchain install $nightly --profile minimal --component rust-src" }
$components = rustup component list --installed --toolchain $nightly
if (-not ($components -contains 'rust-src')) { throw "Install rust-src: rustup component add rust-src --toolchain $nightly" }

$previousFlags = $env:RUSTFLAGS
try {
    $env:RUSTFLAGS = '-C relocation-model=static -C link-arg=-Tcrates/tiny-kernel/linker.ld'
    if ($Linker) { $env:RUSTFLAGS += " -C linker-flavor=gnu-cc -C linker=$Linker" }
    $nightlyArg = "+$nightly"
    $featureArgs = @()
    if ($Features.Count -gt 0) { $featureArgs = @('--features', ($Features -join ',')) }
    cargo $nightlyArg build -Zjson-target-spec '-Zbuild-std=core,compiler_builtins' -Zbuild-std-features=compiler-builtins --release -p aunivra-tiny-kernel --target targets/i686-aunivra.json @featureArgs
    if ($LASTEXITCODE -ne 0) { throw 'Tiny kernel build failed.' }
} finally {
    if ($null -eq $previousFlags) { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue }
    else { $env:RUSTFLAGS = $previousFlags }
}

$previousFlags = $env:RUSTFLAGS
try {
    $env:RUSTFLAGS = '-C relocation-model=static -C link-arg=-Tcrates/tiny-loader/linker.ld'
    if ($Linker) { $env:RUSTFLAGS += " -C linker-flavor=gnu-cc -C linker=$Linker" }
    cargo rustc --release -p aunivra-tiny-loader --target x86_64-unknown-none -- -C relocation-model=static
    if ($LASTEXITCODE -ne 0) { throw 'Tiny BIOS loader build failed.' }
} finally {
    if ($null -eq $previousFlags) { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue }
    else { $env:RUSTFLAGS = $previousFlags }
}

$targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
$kernel = Join-Path $targetRoot 'i686-aunivra/release/aunivra-tiny-kernel'
$loader = Join-Path $targetRoot 'x86_64-unknown-none/release/aunivra-tiny-loader'
$image = Join-Path $repo 'build/aunivra-tiny.img'
python scripts/pack-tiny.py $loader $kernel $image
if ($LASTEXITCODE -ne 0) { throw 'Tiny BIOS image packing failed.' }
Get-Item -LiteralPath $kernel, $image | Select-Object FullName, Length
