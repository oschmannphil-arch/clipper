# Ohne Vollbildoptimierung, damit das Spiel den Bildschirm wirklich allein hat.
$flags = "HKCU:/Software/Microsoft/Windows NT/CurrentVersion/AppCompatFlags/Layers"
[void](New-Item $flags -Force)
Set-ItemProperty $flags (Get-Item vollbild.exe).FullName "~ DISABLEDXMAXIMIZEDWINDOWEDMODE"
"======== ohne Spiel"; ./dup.exe
foreach ($art in "blt 8", "blt 10", "sync 8", "sync 10", "sync 16") {
  "======== $art"
  $p = Start-Process ./vollbild.exe $art.Split(" ") -PassThru -NoNewWindow -RedirectStandardOutput "aus.txt"
  Start-Sleep -Milliseconds 6000
  ./dup.exe
  $p.WaitForExit()
  Get-Content aus.txt | Select-String "s=(3|6) |Full|Resize|hwnd"
}
