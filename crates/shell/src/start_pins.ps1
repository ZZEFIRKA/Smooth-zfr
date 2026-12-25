$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$file=Join-Path $env:TEMP ("smooth-"+[guid]::NewGuid()+".json")
try {
    Export-StartLayout -Path $file
    $items=(Get-Content -LiteralPath $file -Raw -Encoding UTF8 | ConvertFrom-Json).pinnedList
    $apps=Get-StartApps
    $pins=@(foreach ($item in $items) {
        if ($item.packagedAppId) { $item.packagedAppId; continue }
        if ($item.desktopAppId) { $item.desktopAppId; continue }
        if (!$item.desktopAppLink) { continue }
        $link=[Environment]::ExpandEnvironmentVariables($item.desktopAppLink)
        $name=[IO.Path]::GetFileNameWithoutExtension($link)
        $found=@($apps | Where-Object Name -EQ $name)
        if ($found.Count -eq 1) { $found[0].AppID }
        elseif (Test-Path -LiteralPath $link -PathType Leaf) { $link }
    })
    ConvertTo-Json -InputObject $pins -Compress
} finally {
    if(Test-Path -LiteralPath $file){Remove-Item -LiteralPath $file}
}
