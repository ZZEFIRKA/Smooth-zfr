param([string]$When,[string]$Title,[switch]$List,[switch]$AllDay,[switch]$Timed)
$ErrorActionPreference='Stop'
$root=if($env:SMOOTH_HOME){$env:SMOOTH_HOME}else{Join-Path $env:LOCALAPPDATA 'Smooth-zfr'}
$items=Join-Path $root 'events.json'
$epoch=[datetime]::new(1970,1,1)
function Read-SmoothEvents {if(Test-Path -LiteralPath $items){Get-Content -Encoding UTF8 -Raw -LiteralPath $items | ConvertFrom-Json}}
function Is-AllDay($e) {
    if($null -ne $e.all_day){return [bool]$e.all_day}
    return ([long]$e.start % 86400 -eq 0)
}
if ($List) {
    foreach ($e in (Read-SmoothEvents | Sort-Object start)) {[pscustomobject]@{When=$epoch.AddSeconds($e.start).ToString('yyyy-MM-dd HH:mm');Title=$e.title;AllDay=(Is-AllDay $e)}}
    return
}
if ($AllDay -and $Timed) {throw 'Choose either -AllDay or -Timed'}
$format=if($AllDay -and $When -match '^\d{4}-\d{2}-\d{2}$'){'yyyy-MM-dd'}else{'yyyy-MM-dd HH:mm'}
$d=[datetime]::ParseExact($When,$format,[Globalization.CultureInfo]::InvariantCulture)
if ($AllDay -and $d.TimeOfDay -ne [timespan]::Zero) {throw 'An all-day event needs a date or midnight'}
# Older callers used midnight for date-only. Explicit -Timed changes that.
$isAllDay=if($AllDay){$true}elseif($Timed){$false}else{$d.TimeOfDay -eq [timespan]::Zero}
if (!$Title -or !$Title.Trim() -or $Title.Length -gt 240) {throw 'Expected a short single-line title'}
if (@($Title.ToCharArray() | Where-Object { [char]::IsControl($_) }).Count -gt 0) {throw 'Expected a short single-line title'}
$start=[long]($d-$epoch).TotalSeconds
if ($start -lt 0 -or $start -ge 253402300800) {throw 'Event date must be between 1970 and 9999'}
$data=@{title=$Title.Trim(); start=$start; all_day=[bool]$isAllDay}
$dir=Join-Path $root 'calendar-inbox'
New-Item -ItemType Directory -Path $dir -Force|Out-Null
$id=Join-Path $dir ([guid]::NewGuid().ToString())
[IO.File]::WriteAllText("$id.tmp",($data|ConvertTo-Json -Compress),[Text.UTF8Encoding]::new($false))
[IO.File]::Move("$id.tmp","$id.json")
for($i=0;$i -lt 35;$i++){
    Start-Sleep -Milliseconds 200
    if(!(Test-Path -LiteralPath "$id.json")){
        foreach($e in (Read-SmoothEvents)){
            if ($e.title -ceq $data.title -and $e.start -eq $data.start -and (Is-AllDay $e) -eq $data.all_day) {return "Saved $When"}
        }
    }
}
"Queued $When. Check Smooth."
