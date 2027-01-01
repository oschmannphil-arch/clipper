param($api, $satz)
"Windows: $([Environment]::OSVersion.Version) $((Get-CimInstance Win32_OperatingSystem).Caption) $env:PROCESSOR_ARCHITECTURE"
Copy-Item spiel/spiel.exe .; Copy-Item spiel.exe spiel-haken.exe
$layers = "HKCU:/Software/Microsoft/Windows NT/CurrentVersion/AppCompatFlags/Layers"
[void](New-Item $layers -Force); Set-ItemProperty $layers (Get-Item spiel-haken.exe).FullName "~ DISABLEDXMAXIMIZEDWINDOWEDMODE"
$env:PYTHONUTF8 = 1
python -u versuch/messen.py $api $satz
exit 0
