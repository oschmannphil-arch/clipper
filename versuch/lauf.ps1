# Wann gerät ein DirectX-12-Spiel ins exklusive Vollbild, und was sieht die Aufnahme dann?
$store = "HKCU:/System/GameConfigStore"; $layers = "HKCU:/Software/Microsoft/Windows NT/CurrentVersion/AppCompatFlags/Layers"
"Windows: " + [Environment]::OSVersion.Version
[void](New-Item $store -Force -ErrorAction Ignore); [void](New-Item $layers -Force)
$tick = "~ DISABLEDXMAXIMIZEDWINDOWEDMODE"; $script:n = 0
function Run($name, $spiel, [scriptblock]$vorher, [switch]$sehen) {
  $script:n++; $exe = "$PWD\spiel$($script:n).exe"; $aus = "aus$($script:n).txt"; Copy-Item "$spiel.exe" $exe
  & $vorher $exe
  $art = @{}; if ($spiel -eq "elf") { $art.ArgumentList = "sync" }
  $p = Start-Process $exe @art -PassThru -NoNewWindow -RedirectStandardOutput $aus
  if ($sehen) {
    Start-Sleep -Milliseconds 1500
    $hwnd = (Select-String 'hwnd=(\d+)' $aus).Matches[0].Groups[1].Value
    python versuch/messen.py $hwnd 1.5 2>&1
  }
  $p.WaitForExit()
  "{0,-44} {1,-7} {2}" -f $name, $spiel, ((Get-Content $aus | Where-Object { $_ -match "^(s=7|Zeile|WARP|Set)" }) -join " | ")
}
foreach ($spiel in "zwoelf", "elf") {
  Run "ab Werk" $spiel {} -sehen:($spiel -eq "zwoelf")
  Run "Haken" $spiel { param($exe) Set-ItemProperty $layers $exe $tick } -sehen:($spiel -eq "zwoelf")
  Run "EFSEFeatureFlags=0, Enabled=0, FSE=2" $spiel {
    foreach ($v in @(@("GameDVR_EFSEFeatureFlags", 0), @("GameDVR_Enabled", 0), @("GameDVR_FSEBehaviorMode", 2), @("GameDVR_FSEBehavior", 2), @("GameDVR_HonorUserFSEBehaviorMode", 1), @("GameDVR_DXGIHonorFSEWindowsCompatible", 1))) { Set-ItemProperty $store $v[0] $v[1] -Type DWord } }
  Run "__COMPAT_LAYER" $spiel { $env:__COMPAT_LAYER = $tick }
  $env:__COMPAT_LAYER = $null
  Run "danach wieder ohne" $spiel {}
}
exit 0
