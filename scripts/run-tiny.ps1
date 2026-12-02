param([string]$MemorySize = '32K', [switch]$Build)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if ($Build) { & (Join-Path $PSScriptRoot 'build-tiny.ps1') }
$image = Join-Path $repo 'build/aunivra-tiny.img'
if (-not (Test-Path -LiteralPath $image)) { throw 'Build first with .\scripts\build-tiny.ps1' }
$qemu = 'C:\msys64\ucrt64\bin\qemu-system-i386.exe'
if (-not (Test-Path -LiteralPath $qemu)) {
    $command = Get-Command qemu-system-i386.exe -ErrorAction SilentlyContinue
    if (-not $command) { throw 'qemu-system-i386.exe not found.' }
    $qemu = $command.Source
}
$qemuArgs = @('-name', "Aunivra-Tiny-$MemorySize", '-machine', 'pc', '-cpu', 'pentium3', '-m', $MemorySize, '-drive', "format=raw,file=$image,if=ide", '-boot', 'c', '-vga', 'std', '-no-reboot', '-display', 'gtk,zoom-to-fit=on')
& $qemu @qemuArgs
exit $LASTEXITCODE
