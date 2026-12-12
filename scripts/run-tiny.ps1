param(
    [string]$MemorySize = '128K',
    [switch]$Build,
    [switch]$Expanded,
    [switch]$Whpx,
    [switch]$TemporaryData
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if ($Build) { & (Join-Path $PSScriptRoot 'build-tiny.ps1') -Expanded:$Expanded }
$name = if ($Expanded) { 'aunivra-expanded' } else { 'aunivra-tiny' }
$base = Join-Path $repo "build/$name"
if (-not (Test-Path -LiteralPath "$base.rom")) { throw 'Run this command with -Build first.' }
if ($MemorySize -notmatch '^([1-9][0-9]*)([KMG]?)$') { throw 'Expected a size such as 128K.' }
$minimum = if ($Expanded) { 112 } else { 32 }
if ($Matches[2] -eq 'K' -and [long]$Matches[1] -lt $minimum) { throw "This image requires at least $minimum KiB." }
$arch = if ($Whpx) { 'x86_64' } else { 'i386' }
$exe = "qemu-system-$arch.exe"
$qemu = Join-Path 'C:\msys64\ucrt64\bin' $exe
if (-not (Test-Path -LiteralPath $qemu)) { $qemu = (Get-Command $exe).Source }

# Both modes route interrupts through the 8259. WHPX executes on the host CPU.
$qemuArgs = @('-name', $name, '-m', $MemorySize, '-nodefaults',
              '-display', 'none', '-serial', 'mon:stdio', '-bios', "$base.rom")
if ($Whpx) {
    $qemuArgs += @('-accel', 'whpx,kernel-irqchip=off', '-cpu', 'qemu64,-apic,-svm')
} else {
    $qemuArgs += @('-cpu', 'pentium2,-apic')
}
if ($Expanded) {
    # Keep user files separate from all rebuildable artifacts and the boot drive.
    $data = Join-Path $repo 'local/aunivra-data.img'
    if (-not (Test-Path -LiteralPath $data)) {
        python (Join-Path $PSScriptRoot 'init-data.py') $data
        if ($LASTEXITCODE) { throw 'Failed to create data disk.' }
    }
    $item = Get-Item -LiteralPath $data
    if ($item.Length -ne 131072 -or $item.LinkType) { throw "Expected a regular 128 KiB data image at $data" }
    $snapshot = if ($TemporaryData) { 'on' } else { 'off' }
    $qemuArgs += @('-machine', 'pc,pcspk-audiodev=tone', '-audiodev', 'dsound,id=tone',
                   '-drive', "format=raw,file=$base.img,if=ide,index=0,snapshot=on",
                   '-drive', "format=raw,file=$data,if=ide,index=1,snapshot=$snapshot,werror=report,rerror=report",
                   '-netdev', 'user,id=lan,restrict=on', '-device', 'ne2k_isa,netdev=lan,iobase=0x300,irq=9')
} else {
    $qemuArgs += @('-machine', 'pc')
}
Write-Host 'Aunivra serial console. Press Ctrl+A then X to quit QEMU.'
& $qemu @qemuArgs
exit $LASTEXITCODE
