# Startet clipper.exe, drückt Alt+F10 und prüft den gespeicherten Clip.
# Nur für den Testrechner gedacht: beendet clipper am Ende.
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force bericht | Out-Null
$log = "$env:LOCALAPPDATA\dev.clipper.desktop\logs\clipper.log"
$clips = "$env:USERPROFILE\Videos\Clips"

Add-Type -Namespace Win -Name Keys -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, System.UIntPtr extra);'
function Press-Hotkey {
    $alt = 0x12; $f10 = 0x79; $up = 2
    [Win.Keys]::keybd_event($alt, 0, 0, [UIntPtr]::Zero)
    [Win.Keys]::keybd_event($f10, 0, 0, [UIntPtr]::Zero)
    [Win.Keys]::keybd_event($f10, 0, $up, [UIntPtr]::Zero)
    [Win.Keys]::keybd_event($alt, 0, $up, [UIntPtr]::Zero)
}
function Save-Screenshot($name) {
    ffmpeg -loglevel error -y -f gdigrab -i desktop -frames:v 1 "bericht/$name.png"
}

$app = Start-Process target/release/clipper.exe -PassThru
try {
    # Die Suche nach einem Encoder dauert auf einem PC ohne Grafikkarte am längsten.
    $deadline = (Get-Date).AddSeconds(60)
    while (-not (Get-Process ffmpeg -ErrorAction Ignore) -or -not (Select-String -Quiet "Funktioniert" $log)) {
        if ($app.HasExited) { throw "clipper hat sich beendet (Code $($app.ExitCode))" }
        if ((Get-Date) -gt $deadline) { throw "Die Aufnahme startet nicht" }
        Start-Sleep 1
    }
    Start-Sleep 12
    Press-Hotkey
    Start-Sleep 5
    Save-Screenshot "fenster"

    $clip = Get-ChildItem $clips -Filter *.mp4 -ErrorAction Ignore | Select-Object -First 1
    if (-not $clip) { throw "Kein Clip gespeichert" }
    Copy-Item $clip.FullName bericht/
    ffprobe -v error -show_entries "stream=codec_name,width,height,avg_frame_rate,duration" -of compact $clip.FullName
    [double]$seconds = ffprobe -v error -select_streams v -show_entries stream=duration -of csv=p=0 $clip.FullName
    if ($seconds -lt 8) { throw "Der Clip ist nur $seconds s lang" }
    $errors = ffmpeg -v error -i $clip.FullName -f null - 2>&1
    if ($errors) { throw "Der Clip ist beschädigt: $errors" }
} finally {
    Stop-Process -InputObject $app -Force -ErrorAction Ignore
    if (Test-Path $log) { Copy-Item $log bericht/; Get-Content $log }
}
Start-Sleep 2
if (Get-Process ffmpeg -ErrorAction Ignore) { throw "ffmpeg läuft nach dem Beenden weiter" }
