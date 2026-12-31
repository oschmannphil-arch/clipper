# Der Ransomware-Schutz von Windows sperrt den Videos-Ordner. clipper muss dann von allein ausweichen.
# Läuft nach e2e.mjs, clipper ist also schon installiert.
$ErrorActionPreference = 'Stop'
$app = "$env:LOCALAPPDATA\clipper"
$data = "$env:LOCALAPPDATA\dev.clipper.desktop"
Get-Process clipper, ffmpeg -ErrorAction Ignore | Stop-Process -Force
Start-Sleep 2
Remove-Item "$env:APPDATA\dev.clipper.desktop", "$HOME\Videos\Clips" -Recurse -ErrorAction Ignore

Start-Service WinDefend
Set-MpPreference -DisableRealtimeMonitoring $false
$free = (Get-MpPreference).ExclusionPath
if ($free) { Remove-MpPreference -ExclusionPath $free }
Set-MpPreference -EnableControlledFolderAccess Enabled
Start-Sleep 5
$ErrorActionPreference = 'Continue'
& "$app\ffmpeg.exe" -loglevel quiet -y -f lavfi -i testsrc2 -t 1 "$HOME\Videos\probe.mp4"
if (Test-Path "$HOME\Videos\probe.mp4") { throw 'Der Schutz ist nicht an, die Prüfung wäre wertlos.' }

Start-Process "$app\clipper.exe" --tray
Start-Sleep 25
Add-Type -Namespace Win -Name K -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);'
[Win.K]::keybd_event(0x77, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60; [Win.K]::keybd_event(0x77, 0, 2, [UIntPtr]::Zero)
foreach ($i in 1..60) {
  $clip = Get-ChildItem "$HOME\Clips" -Filter *.mp4 -Recurse -ErrorAction Ignore | Select-Object -First 1
  if ($clip) { break }
  Start-Sleep -Milliseconds 500
}
Get-Process clipper, ffmpeg -ErrorAction Ignore | Stop-Process -Force
Get-Content "$data\logs\clipper.log" | Select-String 'Windows|Clips'
if (-not $clip) { throw 'Kein Clip im Ersatzordner' }
& "$app\ffmpeg.exe" -v error -xerror -i $clip.FullName -f null -
if ($LASTEXITCODE) { throw 'Der Clip ist kaputt' }
if ((Get-Content "$env:APPDATA\dev.clipper.desktop\settings.json" -Raw | ConvertFrom-Json).dir -ne "$HOME\Clips") { throw 'Der Ersatzordner wurde nicht gemerkt' }
"ok     Clip trotz Ransomware-Schutz: $($clip.FullName), $([int]($clip.Length / 1KB)) KB"
exit 0
