param(
    [ValidateSet('bios', 'uefi')]
    [string]$Firmware = 'bios',
    [int]$MemoryMb = 128,
    [string]$Cpu = 'max',
    [string]$OvmfCode = $env:AUNIVRA_OVMF_CODE,
    [switch]$Headless,
    [switch]$Build
)
$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent $PSScriptRoot
if ($Firmware -eq 'uefi' -and -not $OvmfCode) {
    $candidate = 'C:\msys64\ucrt64\share\qemu\edk2-x86_64-code.fd'
    if (Test-Path -LiteralPath $candidate) { $OvmfCode = $candidate }
}
if ($Build) { & (Join-Path $PSScriptRoot 'build-hybrid.ps1') }
$image = Join-Path $repo 'build/aunivra-hybrid.img'
if (-not (Test-Path -LiteralPath $image)) { throw 'Build first with .\scripts\build-hybrid.ps1' }

$qemu = Get-Command qemu-system-x86_64.exe -ErrorAction SilentlyContinue
if (-not $qemu) {
    $candidate = 'C:\msys64\ucrt64\bin\qemu-system-x86_64.exe'
    if (Test-Path -LiteralPath $candidate) { $qemuPath = $candidate }
    else { throw 'QEMU not found. Install QEMU or add qemu-system-x86_64.exe to PATH.' }
} else { $qemuPath = $qemu.Source }

if ($Firmware -eq 'uefi') {
    if (-not $OvmfCode -or -not (Test-Path -LiteralPath $OvmfCode)) {
        throw 'Set AUNIVRA_OVMF_CODE or pass -OvmfCode with an OVMF code image.'
    }
    $qemuArgs = @(
        '-name', 'Aunivra-Hybrid-UEFI',
        '-machine', 'q35',
        '-m', "$MemoryMb",
        '-drive', "if=pflash,format=raw,readonly=on,file=$OvmfCode",
        '-drive', "format=raw,file=$image",
        '-no-reboot'
    )
} else {
    $qemuArgs = @(
        '-name', 'Aunivra-Hybrid-BIOS',
        '-machine', 'pc',
        '-cpu', $Cpu,
        '-m', "$MemoryMb",
        '-drive', "format=raw,file=$image,if=ide",
        '-boot', 'c',
        '-vga', 'std',
        '-no-reboot'
    )
}

if ($Headless) {
    $qemuArgs += @('-serial', 'stdio', '-display', 'none')
    & $qemuPath @qemuArgs
    exit $LASTEXITCODE
}

$serialLog = Join-Path $repo "build/hybrid-$Firmware-serial.log"
Remove-Item -LiteralPath $serialLog -Force -ErrorAction SilentlyContinue
$qemuArgs += @('-serial', "file:$serialLog", '-display', 'gtk,zoom-to-fit=on')
$process = Start-Process -FilePath $qemuPath -ArgumentList $qemuArgs -PassThru
"Started Aunivra hybrid $Firmware VM (PID $($process.Id)); serial log: $serialLog"
