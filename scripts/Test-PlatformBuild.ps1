#Requires -Version 7.0
<#
.SYNOPSIS
Build a separate Windows 10 x64 or Windows 11 ARM64 review executable.
.DESCRIPTION
Set CARGO_TARGET_DIR to the existing shared build directory when working in
multiple checkouts. ARM64 linking needs the MSVC ARM64 libraries and linker.
Use -CheckOnly to type-check without linking.
Copy the named artifact into a disposable VM or a native test system and run
the same script with -Smoke -ExistingExecutable PATH to check version and
rendering. Smoke tests use an empty profile and require the target OS and CPU.
#>
[CmdletBinding(DefaultParameterSetName='Build')]
param(
    [Parameter(Mandatory)]
    [ValidateSet('Win10X64','Win11Arm64')]
    [string]$Variant,

    [Parameter(ParameterSetName='Build')]
    [switch]$CheckOnly,

    [Parameter(Mandatory, ParameterSetName='Smoke')]
    [switch]$Smoke,

    [Parameter(Mandatory, ParameterSetName='Smoke')]
    [string]$ExistingExecutable
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'A Windows host with the Microsoft toolchain is required.' }

$arm = $Variant -eq 'Win11Arm64'
if ($arm) {
    $target = 'aarch64-pc-windows-msvc'
    $asset = 'smooth-arm64.exe'
    $machine = 0xaa64
    $features = @()
} else {
    $target = 'x86_64-pc-windows-msvc'
    $asset = 'smooth-win10.exe'
    $machine = 0x8664
    $features = @('--features', 'win10-review')
}

function Assert-Machine([string]$Image, [int]$Machine) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Image))
    try {
        $length = $reader.BaseStream.Length
        if ($length -lt 90 -or $reader.ReadUInt16() -ne 0x5a4d) { throw "Invalid PE image: $Image" }
        $reader.BaseStream.Position = 0x3c
        $offset = $reader.ReadUInt32()
        if ($offset -lt 64 -or $offset -gt ($length - 26)) { throw "Invalid PE header offset: $Image" }
        $reader.BaseStream.Position = $offset
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne $Machine) {
            throw "Unexpected PE architecture: $Image"
        }
        $reader.BaseStream.Position = $offset + 24
        if ($reader.ReadUInt16() -ne 0x020b) { throw "Expected PE32+: $Image" }
    } finally {
        $reader.Dispose()
    }
}

if ($Smoke) {
    $image = (Resolve-Path -LiteralPath $ExistingExecutable).Path
    Assert-Machine $image $machine
    if ([IO.Path]::GetFileName($image) -ne $asset) { throw "Expected review artifact '$asset'." }
    $architecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    $windows = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
    $build = [int]$windows.CurrentBuildNumber
    if ($windows.InstallationType -ne 'Client' -or ($arm -and ($architecture -ne 'Arm64' -or $build -lt 22000)) -or
        (!$arm -and ($architecture -ne 'X64' -or $build -lt 19041 -or $build -ge 22000))) {
        throw "$Variant smoke requires the matching native OS and CPU. Found $architecture build $build."
    }
    $scratch = Join-Path ([IO.Path]::GetTempPath()) "smooth-platform-$([guid]::NewGuid().ToString('N'))"
    $previousProfile, $previousTest = $env:SMOOTH_HOME, $env:SMOOTH_TEST
    New-Item -ItemType Directory -Path $scratch | Out-Null
    try {
        $env:SMOOTH_HOME = Join-Path $scratch 'profile'
        $env:SMOOTH_TEST = '1'
        $log = Join-Path $scratch 'version.txt'
        $process = Start-Process -FilePath $image -ArgumentList '--version' -RedirectStandardOutput $log -Wait -PassThru
        $version = (Get-Content -LiteralPath $log -Raw).Trim()
        if ($process.ExitCode -ne 0 -or $version -notmatch '^Smooth \d+\.\d+\.\d+$') { throw 'Version probe failed.' }
        $png = Join-Path $scratch 'start.png'
        $process = Start-Process -FilePath $image -ArgumentList @('--render','start',('"' + $png + '"')) -Wait -PassThru
        if ($process.ExitCode -ne 0 -or !(Test-Path -LiteralPath $png -PathType Leaf) -or (Get-Item -LiteralPath $png).Length -lt 1000) {
            throw "Start render failed. Review files are in $scratch."
        }
        [pscustomobject]@{ Variant = $Variant; Version = $version; OSBuild = $build; Architecture = $architecture; Preview = $png }
    } finally {
        $env:SMOOTH_HOME, $env:SMOOTH_TEST = $previousProfile, $previousTest
    }
    return
}

Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $action = if ($CheckOnly) { 'check' } else { 'build' }
    & cargo $action --profile fast --locked --jobs 2 -p smooth-shell --target $target @features
    if ($LASTEXITCODE -ne 0) { throw "Cargo $action failed for $Variant." }
    if ($CheckOnly) { return }

    $binary = Join-Path $targetDir "$target/fast/smooth.exe"
    Assert-Machine $binary $machine
    $output = Join-Path $targetDir "platform-review/$Variant"
    New-Item -ItemType Directory -Force $output | Out-Null
    $executable = Join-Path $output $asset
    Copy-Item -LiteralPath $binary -Destination $executable
    Get-FileHash -LiteralPath $executable -Algorithm SHA256
} finally {
    Pop-Location
}
