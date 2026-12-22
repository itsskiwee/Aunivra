param(
    [Parameter(Mandatory)][string]$SigningKey,
    [Parameter(Mandatory)][string]$SigningCertificate,
    [ValidateSet('sbsign', 'osslsigncode')][string]$SigningBackend = 'sbsign',
    [string]$SignTool,
    [string]$VerifyTool
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo
if (-not (Test-Path -LiteralPath $SigningKey -PathType Leaf)) { throw 'Signing key not found.' }
if (-not (Test-Path -LiteralPath $SigningCertificate -PathType Leaf)) { throw 'Signing certificate not found.' }
$keyPath = (Resolve-Path -LiteralPath $SigningKey).Path
$certPath = (Resolve-Path -LiteralPath $SigningCertificate).Path
if (-not $SignTool) { $SignTool = $SigningBackend }
if (-not $VerifyTool) { $VerifyTool = if ($SigningBackend -eq 'sbsign') { 'sbverify' } else { 'osslsigncode' } }
$signCommand = (Get-Command $SignTool -CommandType Application -ErrorAction Stop).Source
$verifyCommand = (Get-Command $VerifyTool -CommandType Application -ErrorAction Stop).Source

# Build the ordinary release artifacts first. The verified loader binds the
# exact ELF subsequently passed to the image packer.
& (Join-Path $PSScriptRoot 'build-hybrid.ps1')
if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }
$kernel = Join-Path $repo 'target/x86_64-unknown-none/release/aunivra-kernel'
$unsigned = Join-Path $repo 'target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi'
$signed = Join-Path $repo 'build/aunivra-verified-loader.efi'
$signedTemporary = Join-Path $repo ("build/aunivra-signed-" + [Guid]::NewGuid().ToString('N') + '.efi')
$shell = Join-Path $repo 'target/x86_64-unknown-none/release/aunivra-user-shell'
$digests = @{
    AUNIVRA_KERNEL_SHA256 = $kernel
    AUNIVRA_INIT_SHA256 = $shell
    AUNIVRA_SHELL_SHA256 = $shell
    AUNIVRA_NET_SHA256 = (Join-Path $repo 'target/x86_64-unknown-none/release/aunivra-net')
}
$previousDigests = @{}
foreach ($name in $digests.Keys) {
    $previousDigests[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    foreach ($name in $digests.Keys) {
        if ($name -ne 'AUNIVRA_KERNEL_SHA256') {
            [Environment]::SetEnvironmentVariable($name, (Get-FileHash -LiteralPath $digests[$name] -Algorithm SHA256).Hash, 'Process')
        }
    }
    cargo rustc --release -p aunivra-kernel --target x86_64-unknown-none --features verified-boot -- -C relocation-model=static -C link-arg=-Tcrates/kernel/linker.ld
    if ($LASTEXITCODE -ne 0) { throw 'Verified kernel build failed.' }
    $env:AUNIVRA_KERNEL_SHA256 = (Get-FileHash -LiteralPath $kernel -Algorithm SHA256).Hash
    cargo build --release -p aunivra-loader-uefi --target x86_64-unknown-uefi --features verified-boot
    if ($LASTEXITCODE -ne 0) { throw 'Verified loader build failed.' }
    if ($SigningBackend -eq 'sbsign') {
        & $signCommand --key $keyPath --cert $certPath --output $signedTemporary $unsigned
    } else {
        & $signCommand sign -certs $certPath -key $keyPath -h sha256 -in $unsigned -out $signedTemporary
    }
    if ($LASTEXITCODE -ne 0) { throw 'UEFI signing failed.' }
    if ($SigningBackend -eq 'sbsign') {
        & $verifyCommand --cert $certPath $signedTemporary
    } else {
        & $verifyCommand verify -CAfile $certPath -in $signedTemporary
    }
    if ($LASTEXITCODE -ne 0) { throw 'UEFI signature verification failed.' }
    Move-Item -LiteralPath $signedTemporary -Destination $signed -Force
    python scripts/pack-hybrid.py `
        --loader target/x86_64-unknown-none/release/aunivra-loader-bios `
        --kernel64 $kernel --kernel32 target/i686-aunivra/release/aunivra-kernel `
        --uefi-loader $signed --kernel-elf $kernel --user-elf $shell `
        --extra-file SHELL.ELF=target/x86_64-unknown-none/release/aunivra-user-shell `
        --extra-file NET.ELF=target/x86_64-unknown-none/release/aunivra-net `
        --uefi-only --output build/aunivra-verified-uefi.img
    if ($LASTEXITCODE -ne 0) { throw 'Verified image packing failed.' }
} finally {
    if (Test-Path -LiteralPath $signedTemporary) { Remove-Item -LiteralPath $signedTemporary -Force }
    foreach ($name in $previousDigests.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previousDigests[$name], 'Process')
    }
}
Get-Item -LiteralPath 'build/aunivra-verified-uefi.img' | Select-Object FullName, Length
