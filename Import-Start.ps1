# Run once, before starting Smooth-zfr. Groups map folder names to zero-based pin indexes.
param([hashtable]$Groups=@{})
$ErrorActionPreference='Stop'
$env:Path="$HOME\.cargo\bin;$env:Path"
$export=Join-Path $env:TEMP ("smooth-"+[guid]::NewGuid()+".json")
try {
    Export-StartLayout -Path $export
    $items=(Get-Content -LiteralPath $export -Raw | ConvertFrom-Json).pinnedList
    $apps=Get-StartApps
    $pins=@(foreach ($item in $items) {
        if ($item.packagedAppId) { $item.packagedAppId; continue }
        if ($item.desktopAppId) { $item.desktopAppId; continue }
        $link=[Environment]::ExpandEnvironmentVariables($item.desktopAppLink)
        $name=[IO.Path]::GetFileNameWithoutExtension($link)
        $matchesByName=@($apps | Where-Object Name -EQ $name)
        if ($matchesByName.Count -eq 1) { $matchesByName[0].AppID; continue }
        if (Test-Path -LiteralPath $link) { $link; continue }
        throw "Could not resolve $name"
    })
    $folders=@{}
    foreach ($name in $Groups.Keys) { $folders[$name]=@($pins[$Groups[$name]]) }
    $sid=[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $key="HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users\$sid"
    $avatar=Get-ItemPropertyValue $key Image192 -ErrorAction SilentlyContinue
    $OutputEncoding=[Text.UTF8Encoding]::new($false)
    Push-Location $PSScriptRoot
    try {
        @{pins=$pins; folders=$folders;avatar=$avatar} | ConvertTo-Json -Depth 6 -Compress | cargo run --locked --profile fast --example import_start
        if ($LASTEXITCODE) { throw 'Import failed' }
    } finally { Pop-Location }
} finally { if(Test-Path -LiteralPath $export){Remove-Item -LiteralPath $export} }
