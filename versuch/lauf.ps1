# Dasselbe Programm noch einmal, bei dem Windows die Vollbildoptimierung nicht anwenden darf.
Copy-Item vollbild.exe vollbild-ohne.exe
$flags = "HKCU:/Software/Microsoft/Windows NT/CurrentVersion/AppCompatFlags/Layers"
[void](New-Item $flags -Force)
Set-ItemProperty $flags (Get-Item vollbild-ohne.exe).FullName "~ DISABLEDXMAXIMIZEDWINDOWEDMODE"
foreach ($art in "flip", "ohne-flip", "ohne-blt") {
  "======== $art"
  $exe = if ($art -like "ohne*") { "./vollbild-ohne.exe" } else { "./vollbild.exe" }
  $p = Start-Process $exe ($art -replace "ohne-") -PassThru -NoNewWindow -RedirectStandardOutput "$art.txt"
  Start-Sleep -Milliseconds 800
  $hwnd = (Select-String 'hwnd=(\d+)' "$art.txt").Matches[0].Groups[1].Value
  python versuch/messen.py $hwnd 0.8 2>&1
  $p.WaitForExit()
  Get-Content "$art.txt" | Select-String "s=(3|6|15) |Full|hwnd"
}
