param([string[]]$Features = @(), [string]$Linker = '', [switch]$Expanded, [string[]]$Files = @())

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

$Features = @(($Features -join ',') -split ',' | Where-Object { $_ })
if ($Expanded) { $Features += 'expanded' }
$programs = [bool]($Features -match '^(programs|init|expanded)$')
if ($Files -and -not $programs -and $Features -notcontains 'storage-ata-pio') {
    throw 'Use -Expanded or enable storage-ata-pio to read packaged files.'
}
$nightly = 'nightly-2026-11-17-x86_64-pc-windows-gnu'
rustup run $nightly rustc --version *> $null
if ($LASTEXITCODE -ne 0) { throw "Install the pinned i686 toolchain: rustup toolchain install $nightly --profile minimal --component rust-src" }
$components = rustup component list --installed --toolchain $nightly
if (-not ($components -contains 'rust-src')) { throw "Install rust-src: rustup component add rust-src --toolchain $nightly" }

$targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
$previousFlags = $env:RUSTFLAGS
try {
    $env:RUSTFLAGS = '-C relocation-model=static -C link-arg=-Tcrates/tiny-kernel/linker.ld'
    if ($Linker) { $env:RUSTFLAGS += " -C linker-flavor=gnu-cc -C linker=$Linker" }
    $nightlyArg = "+$nightly"
    $featureArgs = @()
    if ($Features) { $featureArgs = @('--features', ($Features -join ',')) }
    $i686 = @('-Zjson-target-spec', '-Zbuild-std=core,compiler_builtins', '-Zbuild-std-features=compiler-builtins-mem', '--release', '--target', 'targets/i686-aunivra.json')
    cargo $nightlyArg build @i686 -p aunivra-tiny-kernel @featureArgs
    if ($LASTEXITCODE -ne 0) { throw 'Tiny kernel build failed.' }

    if ($programs) {
        $env:RUSTFLAGS = '-C relocation-model=static -C link-arg=-Tcrates/tiny-abi/user.ld -C link-arg=--nmagic'
        if ($Linker) { $env:RUSTFLAGS += " -C linker-flavor=gnu-cc -C linker=$Linker" }
        cargo $nightlyArg build @i686 -p aunivra-tiny-abi --bins
        if ($LASTEXITCODE -ne 0) { throw 'User applications failed to build.' }
    }

    $env:RUSTFLAGS = '-C relocation-model=static -C link-arg=-Tcrates/tiny-loader/linker.ld'
    if ($Linker) { $env:RUSTFLAGS += " -C linker-flavor=gnu-cc -C linker=$Linker" }
    cargo build --release -p aunivra-tiny-loader --target x86_64-unknown-none
    if ($LASTEXITCODE -ne 0) { throw 'Tiny BIOS loader build failed.' }
} finally {
    if ($null -eq $previousFlags) { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue }
    else { $env:RUSTFLAGS = $previousFlags }
}

$kernel = Join-Path $targetRoot 'i686-aunivra/release/aunivra-tiny-kernel'
$loader = Join-Path $targetRoot 'x86_64-unknown-none/release/aunivra-tiny-loader'
$name = if ($Features) { 'aunivra-expanded' } else { 'aunivra-tiny' }
$image = Join-Path $repo "build/$name.img"
$packArgs = @()
if ($programs) { $packArgs += @('--programs', (Join-Path $targetRoot 'i686-aunivra/release')) }
foreach ($file in $Files) { $packArgs += @('--add', $file) }
python scripts/pack-tiny.py $loader $kernel $image @packArgs
if ($LASTEXITCODE -ne 0) { throw 'Tiny BIOS image packing failed.' }
Write-Host "Built build/$name.img and build/$name.rom"
