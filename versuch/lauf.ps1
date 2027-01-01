# Nimmt das nachgestellte Spiel so auf wie clipper: am Fenster, am Bildschirm und mit ddagrab.
$ff = (Get-ChildItem C:/ProgramData/chocolatey/lib/ffmpeg -Recurse -Filter ffmpeg.exe | Select-Object -First 1).FullName
function rec($name, $src, $sec) {
  Start-Process $ff "-v error -y -r 30 -f lavfi -i $src -t $sec -fps_mode vfr -vf hwdownload,format=bgra,scale=320:180,format=yuv420p -c:v libx264 -preset ultrafast -g 1 $name.mkv" -PassThru -NoNewWindow -RedirectStandardError "$name.log"
}
# Dasselbe Programm noch einmal, bei dem Windows die Vollbildoptimierung nicht anwenden darf.
Copy-Item vollbild.exe vollbild-ohne.exe
$flags = "HKCU:/Software/Microsoft/Windows NT/CurrentVersion/AppCompatFlags/Layers"
[void](New-Item $flags -Force)
Set-ItemProperty $flags (Get-Item vollbild-ohne.exe).FullName "~ DISABLEDXMAXIMIZEDWINDOWEDMODE"
foreach ($art in "blt", "ohne-blt", "ohne-flip") {
  "======== $art"
  $exe = if ($art -like "ohne*") { "./vollbild-ohne.exe" } else { "./vollbild.exe" }
  $p = Start-Process $exe ($art -replace "ohne-")  -PassThru -NoNewWindow -RedirectStandardOutput "$art.txt"
  Start-Sleep -Milliseconds 1500
  $hwnd = (Select-String 'hwnd=(\d+)' "$art.txt").Matches[0].Groups[1].Value
  $mon = (Add-Type -PassThru -Name "M$($art -replace '-')" -MemberDefinition '[DllImport("user32.dll")] public static extern System.IntPtr MonitorFromWindow(System.IntPtr h, uint f);')::MonitorFromWindow([IntPtr][int64]$hwnd, 1)
  $all = @(rec "$art-fenster-ab-menue" "gfxcapture=hwnd=${hwnd}:max_framerate=60" 24)
  Start-Sleep 6
  $all += rec "$art-fenster" "gfxcapture=hwnd=${hwnd}:max_framerate=60" 16
  $all += rec "$art-bildschirm" "gfxcapture=hmonitor=${mon}:max_framerate=60" 16
  $all += rec "$art-dda" "ddagrab=framerate=500:dup_frames=0" 16
  $p.WaitForExit()
  Start-Sleep 2
  $all | Where-Object { !$_.HasExited } | ForEach-Object { "haengt: $($_.Id)"; $_.Kill() }
  Start-Sleep 1
  Get-Content "$art.txt"
  Get-ChildItem "$art-*.log" | ForEach-Object {
    "--- $($_.BaseName)"
    Get-Content $_.FullName | Select-Object -First 4
    python versuch/farben.py $ff "$($_.BaseName).mkv"
  }
}
