#Requires -Version 7.0
<#
.SYNOPSIS
Build the separate Windows 10 x64 review executable on a native x64 Windows host.
.DESCRIPTION
Set CARGO_TARGET_DIR to the existing shared build directory when working in
multiple checkouts. Only the x64 Microsoft toolchain is supported.
Use -CheckOnly to type-check without linking.
Copy the named artifact into a disposable VM or a native test system and run
the same script with -Smoke -ExistingExecutable PATH -ExpectedSha256 HASH
to check the exact build artifact, version and
rendering. Review binaries refuse installation, normal shell startup, updates
and access to an existing profile. Smoke checks only a synthetic Start image.
This diagnostic is for a native Windows 10 22H2 x64 client, build 19045.
#>
[CmdletBinding(DefaultParameterSetName='Build')]
param(
    [ValidateSet('Win10X64')]
    [string]$Variant = 'Win10X64',

    [Parameter(ParameterSetName='Build')]
    [switch]$CheckOnly,

    [Parameter(Mandatory, ParameterSetName='Smoke')]
    [switch]$Smoke,

    [Parameter(Mandatory, ParameterSetName='Smoke')]
    [string]$ExistingExecutable,

    [Parameter(Mandatory, ParameterSetName='Smoke')]
    [ValidatePattern('^[0-9a-fA-F]{64}$')]
    [string]$ExpectedSha256
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'A Windows host with the Microsoft toolchain is required.' }

$architecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
$processArchitecture = [System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()
if ($architecture -ne 'X64' -or $processArchitecture -ne 'X64') { throw 'A native Windows x64 host and x64 process are required.' }
$target = 'x86_64-pc-windows-msvc'
$asset = 'smooth-win10.exe'
$machine = 0x8664
$receipt = 'smooth-platform-v1 win10-x64-review'
$features = @('--features', 'win10-review')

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

# Only an explicitly launched, locally verified artifact is probed. Bound each
# diagnostic process; never wait forever or start the real shell.
function Invoke-Probe([string]$Image, [string[]]$Arguments, [string]$Log, [int]$TimeoutMs = 20000) {
    $child = Start-Process -FilePath $Image -ArgumentList $Arguments -RedirectStandardOutput $Log -PassThru
    try {
        if (!$child.WaitForExit($TimeoutMs)) {
            if (!$child.HasExited) { $child.Kill() }
            throw 'The review diagnostic timed out.'
        }
        if ($child.ExitCode -ne 0) { throw "The review diagnostic failed (exit $($child.ExitCode))." }
        if ((Get-Item -LiteralPath $Log).Length -gt 4096) { throw 'Review diagnostic stdout exceeded the permitted receipt.' }
        ([string](Get-Content -LiteralPath $Log -Raw)).Trim()
    } finally { $child.Dispose() }
}

# The diagnostic does not use a network or redirected TEMP, including its
# own stdout logs. Check ordinary parents from the drive down before creating.
function Get-LocalTemp {
    $temp = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
    if ($temp -notmatch '^[A-Za-z]:[\\/]') { throw 'Review TEMP must be on a local fixed drive.' }
    $root = [IO.Path]::GetPathRoot($temp)
    if ([IO.DriveInfo]::new($root).DriveType -ne [IO.DriveType]::Fixed) { throw 'Review TEMP must be on a local fixed drive.' }
    $directory = [IO.DirectoryInfo]::new($root)
    $parts = @($temp.Substring($root.Length) -split '[\\/]' | Where-Object { $_ -ne '' })
    foreach ($part in (@('') + $parts)) {
        if ($part -ne '') { $directory = [IO.DirectoryInfo]::new([IO.Path]::Combine($directory.FullName, $part)) }
        if (!$directory.Exists -or ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Review TEMP may not use a redirected parent.'
        }
    }
    $temp
}

function Assert-Flavor([string]$Image, [string]$Expected) {
    $null = Get-LocalTemp
    $log = New-TemporaryFile
    try {
        $compiled = Invoke-Probe $Image @('--platform') $log.FullName
        if ($compiled -cne $Expected) { throw "Wrong compiled build flavor. Expected '$Expected', got '$compiled'." }
    } finally { Remove-Item -LiteralPath $log.FullName -Force }
}

if ($Smoke) {
    $image = (Resolve-Path -LiteralPath $ExistingExecutable).Path
    Assert-Machine $image $machine
    if ([IO.Path]::GetFileName($image) -ne $asset) { throw "Expected review artifact '$asset'." }
    $windows = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
    $build = [int]$windows.CurrentBuildNumber
    if ($windows.InstallationType -ne 'Client' -or $build -ne 19045) {
        throw "$Variant smoke requires the matching native OS and CPU. Found $architecture build $build."
    }
    $scratch = Join-Path (Get-LocalTemp) "smooth-platform-$([guid]::NewGuid().ToString('N'))"
    $previousProfile, $previousTest = $env:SMOOTH_HOME, $env:SMOOTH_TEST
    # Retain this exact review image without write/delete sharing through
    # every native probe. Never execute an arbitrary same-named PE.
    $held = [IO.File]::Open($image, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $actual = (Get-FileHash -InputStream $held -Algorithm SHA256).Hash
        if ($actual -ne $ExpectedSha256) { throw 'The review artifact does not match the explicitly supplied SHA256.' }
        New-Item -ItemType Directory -Path $scratch | Out-Null
        $env:SMOOTH_HOME = Join-Path $scratch 'profile'
        $env:SMOOTH_TEST = '1'
        Assert-Flavor $image $receipt
        $log = Join-Path $scratch 'version.txt'
        $version = Invoke-Probe $image @('--version') $log
        if ($version -notmatch '^Smooth \d+\.\d+\.\d+$') { throw 'Version probe failed.' }
        $png = Join-Path $scratch 'start.png'
        $renderLog = Join-Path $scratch 'render.txt'
        $null = Invoke-Probe $image @('--render','start',('"' + $png + '"')) $renderLog 60000
        if (!(Test-Path -LiteralPath $png -PathType Leaf) -or (Get-Item -LiteralPath $png).Length -lt 1000) {
            throw "Start render failed. Review files are in $scratch."
        }
        [pscustomobject]@{ Variant = $Variant; Flavor = $receipt; Version = $version; SHA256 = $actual; OSBuild = $build; Architecture = $architecture; Preview = $png; Scope = 'synthetic diagnostic only' }
    } finally {
        $env:SMOOTH_HOME, $env:SMOOTH_TEST = $previousProfile, $previousTest
        $held.Dispose()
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
    # x64 flavor proof is needed even though both x64 images are PE32+.
    Assert-Flavor $binary $receipt
    $output = Join-Path $targetDir "platform-review/$Variant"
    New-Item -ItemType Directory -Force $output | Out-Null
    $executable = Join-Path $output $asset
    Copy-Item -LiteralPath $binary -Destination $executable
    Get-FileHash -LiteralPath $executable -Algorithm SHA256
} finally {
    Pop-Location
}
