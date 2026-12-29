# Run on Windows with a desktop graphics device. Each graphics fixture owns
# its own WinRT dispatcher, so never reuse a test process across these cases.
[CmdletBinding()]
param([switch]$MeasureInstalledApps)
$ErrorActionPreference = 'Stop'
$previous = $env:SMOOTH_HOME
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $env:SMOOTH_HOME = Join-Path (Get-Location) ("target\desktop-test-" + [guid]::NewGuid().ToString('N'))
    $filters = @('native_notebook_controls_and_multiline_hit_testing')
    if ($MeasureInstalledApps) {
        Write-Output 'Installed app timings from the 0.6 launcher are unavailable on 0.7.1.'
    }
    cargo build --profile fast --locked -p smooth-shell
    if ($LASTEXITCODE) { throw 'Desktop build failed.' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $exe = (Resolve-Path (Join-Path $target 'fast/smooth.exe')).Path
    New-Item -ItemType Directory -Force $env:SMOOTH_HOME | Out-Null
    foreach ($view in 'start','bar','home','notebook','spotify-zfr') {
        $path = Join-Path $env:SMOOTH_HOME "$view.png"
        $process = Start-Process $exe -ArgumentList @('--render',$view,('"'+$path+'"'),'ru','scale=0.8') -PassThru -Wait -WindowStyle Hidden
        if ($process.ExitCode -or !(Test-Path $path) -or (Get-Item $path).Length -lt 1000) { throw "Failed to render $view" }
        Write-Output "PASS $view"
    }
    foreach ($filter in $filters) {
        $output = cargo test --locked --profile fast -p smooth-shell $filter -- --ignored --test-threads=1 --nocapture
        if ($LASTEXITCODE -ne 0 -or @($output | Select-String '^test result: ok\. 1 passed;').Count -ne 1) {
            $output | Write-Output
            throw "Expected one successful test for $filter"
        }
        $output | Select-String 'settings frames|queries in' | ForEach-Object { Write-Output $_.Line }
        Write-Output "PASS $filter"
    }
} finally {
    $env:SMOOTH_HOME = $previous
    Pop-Location
}
