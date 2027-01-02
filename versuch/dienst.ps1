# Welcher Dienst steckt hinter 0x80070422, und wie schaltet man ihn wieder ein?
$ff = (Get-Item mit/ffmpeg.exe).FullName
$root = 'HKLM:\SYSTEM\CurrentControlSet\Services'
function Lage($wann) {
    $keys = Get-ChildItem $root | Where-Object PSChildName -Like 'CaptureService*' | ForEach-Object { "$($_.PSChildName): Start=$($_.GetValue('Start')) Type=$($_.GetValue('Type')) UserServiceFlags=$($_.GetValue('UserServiceFlags'))" }
    "MESSUNG $wann | $($keys -join ' | ') | laeuft: $((Get-Service CaptureService* -ErrorAction Ignore | ForEach-Object { "$($_.Name)=$($_.Status)/$($_.StartType)" }) -join ', ')"
}
function Probe($wann) {
    $out = & cmd /c "`"$ff`" -v error -init_hw_device d3d11va=x -f lavfi -i gfxcapture=monitor_idx=0 -frames:v 3 -f null - 2>&1" | Out-String
    $line = ($out -split "`n" | Where-Object { $_ -match '0x8|error|Failed' } | Select-Object -First 1)
    "MESSUNG $wann | WGC: $(if ($LASTEXITCODE -eq 0) { 'geht' } else { "geht nicht: $line" })"
}
"MESSUNG Windows $([Environment]::OSVersion.Version)"
Lage 'Anfang'; Probe 'Anfang'; Lage 'nach der ersten Aufnahme'
$user = (Get-Service 'CaptureService_*' -ErrorAction Ignore | Select-Object -First 1).Name
# 1. Nur die Vorlage aus
Set-ItemProperty "$root\CaptureService" Start 4; Get-Service CaptureService_* -ErrorAction Ignore | Stop-Service -Force -ErrorAction Ignore; Start-Sleep 2
Lage 'Vorlage aus'; Probe 'Vorlage aus'
# 2. Auch der Dienst dieses Kontos
if ($user) { & sc.exe config $user start= disabled 2>&1 | ForEach-Object { "MESSUNG sc: $_" }; & sc.exe stop $user | Out-Null; Start-Sleep 2; Lage 'beide aus'; Probe 'beide aus' }
# 3. Zurück mit der Registry, ohne Neustart
Set-ItemProperty "$root\CaptureService" Start 3; if ($user) { Set-ItemProperty "$root\$user" Start 3 }; Start-Sleep 1
Lage 'Registry an'; Probe 'Registry an'
# 4. Zurück mit sc
& sc.exe config CaptureService start= demand 2>&1 | ForEach-Object { "MESSUNG sc Vorlage: $_" }
if ($user) { & sc.exe config $user start= demand 2>&1 | ForEach-Object { "MESSUNG sc Konto: $_" } }; Start-Sleep 1
Lage 'sc an'; Probe 'sc an'
