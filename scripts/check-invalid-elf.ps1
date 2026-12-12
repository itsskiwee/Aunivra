$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent $PSScriptRoot
$ovmf = $env:AUNIVRA_OVMF_CODE
if (-not $ovmf) { $ovmf = 'C:\msys64\ucrt64\share\qemu\edk2-x86_64-code.fd' }
if (-not (Test-Path -LiteralPath $ovmf)) { throw "Set AUNIVRA_OVMF_CODE to an OVMF code image: $ovmf" }
$qemu = Get-Command qemu-system-x86_64.exe -ErrorAction SilentlyContinue
if (-not $qemu) { $qemuPath = 'C:\msys64\ucrt64\bin\qemu-system-x86_64.exe' }
else { $qemuPath = $qemu.Source }
if (-not (Test-Path -LiteralPath $qemuPath)) { throw 'QEMU not found.' }

$kernelPath = Join-Path $repo 'target/x86_64-unknown-none/release/aunivra-kernel'
$loaderPath = Join-Path $repo 'target/x86_64-unknown-uefi/release/aunivra-loader-uefi.efi'
if (-not (Test-Path -LiteralPath $kernelPath) -or -not (Test-Path -LiteralPath $loaderPath)) {
    throw 'Run .\scripts\build.ps1 -Full first.'
}
$bootDir = Join-Path $repo 'build/uefi/EFI/BOOT'
$kernelDir = Join-Path $repo 'build/uefi/AUNIVRA'
New-Item -ItemType Directory -Force -Path $bootDir, $kernelDir | Out-Null
Copy-Item -LiteralPath $loaderPath -Destination (Join-Path $bootDir 'BOOTX64.EFI') -Force
$kernelVolumePath = Join-Path $kernelDir 'KERNEL64.ELF'
$original = [System.IO.File]::ReadAllBytes($kernelPath)

function Set-U16([byte[]]$data, [int]$offset, [UInt16]$value) {
    [BitConverter]::GetBytes($value).CopyTo($data, $offset)
}
function Set-U32([byte[]]$data, [int]$offset, [UInt32]$value) {
    [BitConverter]::GetBytes($value).CopyTo($data, $offset)
}
function Set-U64([byte[]]$data, [int]$offset, [UInt64]$value) {
    [BitConverter]::GetBytes($value).CopyTo($data, $offset)
}

$phoff = [int][BitConverter]::ToUInt64($original, 32)
$phentsize = [int][BitConverter]::ToUInt16($original, 54)
$phnum = [int][BitConverter]::ToUInt16($original, 56)
$loadHeaders = @()
for ($i = 0; $i -lt $phnum; $i++) {
    $at = $phoff + $i * $phentsize
    if ([BitConverter]::ToUInt32($original, $at) -eq 1) { $loadHeaders += $at }
}
if ($loadHeaders.Count -lt 2) { throw 'The built kernel needs two PT_LOAD segments for overlap fixtures.' }

function Invoke-InvalidCase([string]$Name, [string]$ExpectedCode, [byte[]]$Image, [switch]$Missing) {
    $serial = Join-Path $repo "build/invalid-$Name.serial.log"
    Remove-Item -LiteralPath $serial -Force -ErrorAction SilentlyContinue
    if ($Missing) { Remove-Item -LiteralPath $kernelVolumePath -Force -ErrorAction SilentlyContinue }
    else { [System.IO.File]::WriteAllBytes($kernelVolumePath, $Image) }

    $fat = Join-Path $repo 'build/uefi'
    $args = @(
        '-name', "Aunivra-$Name", '-machine', 'q35', '-m', '128',
        '-drive', "if=pflash,format=raw,readonly=on,file=$ovmf",
        '-drive', "format=raw,file=fat:rw:$fat",
        '-no-reboot', '-serial', "file:$serial", '-display', 'none'
    )
    $process = Start-Process -FilePath $qemuPath -ArgumentList $args -WindowStyle Hidden -PassThru
    $found = $false
    try {
        for ($attempt = 0; $attempt -lt 80; $attempt++) {
            Start-Sleep -Milliseconds 100
            if (Test-Path -LiteralPath $serial) {
                $output = Get-Content -LiteralPath $serial -Raw
                if ($output -match [regex]::Escape("code=$ExpectedCode")) { $found = $true; break }
            }
            if ($process.HasExited) { break }
        }
        if (-not $found) {
            $output = if (Test-Path -LiteralPath $serial) { Get-Content -LiteralPath $serial -Raw } else { '<no serial output>' }
            throw "$Name expected $ExpectedCode; serial output: $output"
        }
        "PASS $Name -> $ExpectedCode"
    } finally {
        if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force }
        $process.Dispose()
    }
}

try {
    Invoke-InvalidCase 'missing' 'KERNEL_MISSING' $null -Missing

    $bad = [byte[]]$original.Clone(); $bad[0] = 0
    Invoke-InvalidCase 'bad-magic' 'ELF_BAD_MAGIC' $bad
    $bad = [byte[]]$original.Clone(); $bad[4] = 1
    Invoke-InvalidCase 'wrong-class' 'ELF_WRONG_CLASS' $bad
    $bad = [byte[]]$original.Clone(); Set-U16 $bad 18 3
    Invoke-InvalidCase 'wrong-machine' 'ELF_WRONG_MACHINE' $bad
    $bad = [byte[]]$original.Clone(); Set-U16 $bad 16 3
    Invoke-InvalidCase 'wrong-type' 'ELF_WRONG_TYPE' $bad

    $bad = [byte[]]$original.Clone()
    for ($i = 0; $i -lt $phnum; $i++) { Set-U32 $bad ($phoff + $i * $phentsize) 0 }
    Invoke-InvalidCase 'no-load-segments' 'ELF_NO_LOAD_SEGMENTS' $bad

    $bad = [byte[]]$original.Clone(); Set-U64 $bad 24 ([Convert]::ToUInt64('FFFFFFFF90000000', 16))
    Invoke-InvalidCase 'bad-entry' 'ELF_BAD_ENTRY' $bad
    $bad = [byte[]]$original.Clone()
    Set-U64 $bad ($loadHeaders[1] + 16) ([BitConverter]::ToUInt64($bad, $loadHeaders[0] + 16))
    Set-U64 $bad ($loadHeaders[1] + 24) ([BitConverter]::ToUInt64($bad, $loadHeaders[0] + 24))
    Invoke-InvalidCase 'overlapping-segments' 'ELF_SEGMENT_OVERLAP' $bad

    $bad = [byte[]]$original.Clone(); Set-U64 $bad ($loadHeaders[0] + 24) 0x1000
    Invoke-InvalidCase 'segment-out-of-range' 'ELF_SEGMENT_RANGE' $bad
    $bad = [byte[]]$original.Clone(); Set-U64 $bad ($loadHeaders[0] + 8) ([UInt64]($bad.Length - 4)); Set-U64 $bad ($loadHeaders[0] + 32) 16; Set-U64 $bad ($loadHeaders[0] + 40) 16
    Invoke-InvalidCase 'truncated-segment' 'ELF_TRUNCATED' $bad
    Invoke-InvalidCase 'truncated-header' 'ELF_TRUNCATED' ([byte[]]$original[0..31])

    $large = [byte[]]::new(1024 * 1024 + 1)
    [Array]::Copy($original, $large, $original.Length)
    Invoke-InvalidCase 'oversized' 'KERNEL_TOO_LARGE' $large
} finally {
    [System.IO.File]::WriteAllBytes($kernelVolumePath, $original)
}
