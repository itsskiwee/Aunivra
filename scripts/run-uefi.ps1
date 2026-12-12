param(
    [string]$OvmfCode = $env:AUNIVRA_OVMF_CODE,
    [int]$MemoryMb = 128,
    [switch]$Headless,
    [string]$KernelImage
)
$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent $PSScriptRoot
if (-not $OvmfCode) {
    $candidate = 'C:\msys64\ucrt64\share\qemu\edk2-x86_64-code.fd'
    if (Test-Path -LiteralPath $candidate) { $OvmfCode = $candidate }
}
$qemu = Get-Command qemu-system-x86_64.exe -ErrorAction SilentlyContinue
if (-not $qemu) {
    $candidate = 'C:\msys64\ucrt64\bin\qemu-system-x86_64.exe'
    if (Test-Path -LiteralPath $candidate) { $qemuPath = $candidate }
    else { throw 'QEMU not found. Install QEMU or add qemu-system-x86_64.exe to PATH.' }
} else { $qemuPath = $qemu.Source }

if (-not $OvmfCode) {
    throw 'Set AUNIVRA_OVMF_CODE to the path of an OVMF code firmware image.'
}
if (-not (Test-Path -LiteralPath $OvmfCode)) {
    throw "OVMF code image not found: $OvmfCode"
}

$efi = Join-Path $repo 'target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi'
if (-not (Test-Path -LiteralPath $efi)) { throw 'Build first with .\scripts\build.ps1 -Full' }
if ($KernelImage -and -not [System.IO.Path]::IsPathRooted($KernelImage)) {
    $KernelImage = Join-Path $repo $KernelImage
}
$kernel = if ($KernelImage) { (Resolve-Path -LiteralPath $KernelImage).Path } else { Join-Path $repo 'target/x86_64-unknown-none/release/aunivra-kernel' }
if (-not (Test-Path -LiteralPath $kernel)) { throw "Kernel image not found: $kernel" }
$bootDir = Join-Path $repo 'build/uefi/EFI/BOOT'
New-Item -ItemType Directory -Force -Path $bootDir | Out-Null
Copy-Item -LiteralPath $efi -Destination (Join-Path $bootDir 'BOOTX64.EFI') -Force
$kernelDir = Join-Path $repo 'build/uefi/AUNIVRA'
New-Item -ItemType Directory -Force -Path $kernelDir | Out-Null
Copy-Item -LiteralPath $kernel -Destination (Join-Path $kernelDir 'KERNEL64.ELF') -Force

$qemuArgs = @(
    '-name', 'Aunivra',
    '-machine', 'q35',
    '-m', "$MemoryMb",
    '-drive', "if=pflash,format=raw,readonly=on,file=$OvmfCode",
    '-drive', "format=raw,file=fat:rw:$((Join-Path $repo 'build/uefi'))",
    '-device', 'isa-debug-exit,iobase=0xf4,iosize=0x04',
    '-no-reboot'
)
if ($Headless) {
    $qemuArgs += @('-serial', 'stdio', '-display', 'none')
} else {
    $serialLog = Join-Path $repo 'build/serial.log'
    Remove-Item -LiteralPath $serialLog -Force -ErrorAction SilentlyContinue
    $qemuArgs += @('-serial', "file:$serialLog", '-display', 'gtk,zoom-to-fit=on')
}
& $qemuPath @qemuArgs
exit $LASTEXITCODE
