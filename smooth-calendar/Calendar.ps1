param([string]$When,[string]$Title,[switch]$List)
$ErrorActionPreference='Stop'
$root=Join-Path $env:LOCALAPPDATA 'Smooth-zfr'
$items=Join-Path $root 'events.json'
$epoch=[datetime]::new(1970,1,1)
function Read-SmoothEvents {
    if(Test-Path -LiteralPath $items){Get-Content -Encoding UTF8 -Raw -LiteralPath $items | ConvertFrom-Json}
}
if ($List) {
    foreach ($e in (Read-SmoothEvents | Sort-Object start)) {
        [pscustomobject]@{When=$epoch.AddSeconds($e.start).ToString('yyyy-MM-dd HH:mm');Title=$e.title}
    }
    return
}
$d=[datetime]::ParseExact($When,'yyyy-MM-dd HH:mm',[Globalization.CultureInfo]::InvariantCulture)
if (!$Title.Trim() -or $Title.Length -gt 240 -or $Title -match '[\x00-\x1F]') {throw 'Expected a short single-line title'}
$data=@{title=$Title.Trim(); start=[long]($d-$epoch).TotalSeconds}
$dir=Join-Path $root 'calendar-inbox'
New-Item -ItemType Directory -Path $dir -Force|Out-Null
$id=Join-Path $dir ([guid]::NewGuid().ToString())
[IO.File]::WriteAllText("$id.tmp",($data|ConvertTo-Json -Compress),[Text.UTF8Encoding]::new($false))
[IO.File]::Move("$id.tmp","$id.json")
for($i=0;$i -lt 35;$i++){
    Start-Sleep -Milliseconds 200
    if(!(Test-Path -LiteralPath "$id.json")){
        foreach($e in (Read-SmoothEvents)){if ($e.title -ceq $data.title -and $e.start -eq $data.start) {return "Saved $When"}}
    }
}
"Queued $When. Check Smooth."
