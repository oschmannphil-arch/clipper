# Welche Windows-Einstellungen machen aus dem gewöhnlichen Vollbild ein exklusives, und hilft Zurücknehmen sofort?
$store = "HKCU:/System/GameConfigStore"; $layers = "HKCU:/Software/Microsoft/Windows NT/CurrentVersion/AppCompatFlags/Layers"
"Windows: " + [Environment]::OSVersion.Version
"Ab Werk:"; Get-ItemProperty $store -ErrorAction Ignore | Select-Object Game* | Format-List | Out-String | % Trim
[void](New-Item $store -Force -ErrorAction Ignore); [void](New-Item $layers -Force)
$script:n = 0
function Run($name, $art, [scriptblock]$vorher) {
  $script:n++; $exe = "$PWD\spiel$($script:n).exe"; Copy-Item vollbild.exe $exe
  & $vorher $exe
  $p = Start-Process $exe $art -PassThru -NoNewWindow -RedirectStandardOutput "aus$($script:n).txt"; $p.WaitForExit()
  $line = Get-Content "aus$($script:n).txt" | Where-Object { $_ -match "^s=4 " }
  "{0,-46} {1,-5} {2}" -f $name, $art, $line
}
function Tweak($values) { foreach ($k in $values.Keys) { Set-ItemProperty $store $k $values[$k] -Type DWord } }
function Clear-Tweak { foreach ($k in "GameDVR_FSEBehaviorMode", "GameDVR_FSEBehavior", "GameDVR_HonorUserFSEBehaviorMode", "GameDVR_DXGIHonorFSEWindowsCompatible") { Set-ItemProperty $store $k 0 -Type DWord } }
foreach ($art in "blt", "sync") {
  Run "ab Werk" $art {}
  Run "nur FSEBehaviorMode=2" $art { Tweak @{ GameDVR_FSEBehaviorMode = 2 } }
  Run "dazu HonorUserFSEBehaviorMode=1" $art { Tweak @{ GameDVR_HonorUserFSEBehaviorMode = 1 } }
  Run "dazu DXGIHonorFSEWindowsCompatible=1" $art { Tweak @{ GameDVR_DXGIHonorFSEWindowsCompatible = 1; GameDVR_FSEBehavior = 2 } }
  Run "alles wieder 0" $art { Clear-Tweak }
  Run "Haken bei Kompatibilität" $art { param($exe) Set-ItemProperty $layers $exe "~ DISABLEDXMAXIMIZEDWINDOWEDMODE" }
  Run "derselbe Haken wieder weg" $art { param($exe) Set-ItemProperty $layers $exe "~ DISABLEDXMAXIMIZEDWINDOWEDMODE"; Remove-ItemProperty $layers $exe }
}
"--- dasselbe Programm: erst mit Haken, dann ohne"
$exe = "$PWD\gleich.exe"; Copy-Item vollbild.exe $exe
foreach ($haken in $true, $false) {
  if ($haken) { Set-ItemProperty $layers $exe "~ DISABLEDXMAXIMIZEDWINDOWEDMODE" } else { Remove-ItemProperty $layers $exe }
  (Start-Process $exe "blt" -PassThru -NoNewWindow -RedirectStandardOutput "g.txt").WaitForExit()
  "Haken=$haken  " + (Get-Content g.txt | Where-Object { $_ -match "^s=4 " })
}
exit 0
