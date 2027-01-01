# Warum scheitern gfxcapture und ddagrab ohne Grafikkarte, und laufen sie mit der Hilfs-DLL?
$ErrorActionPreference = "Continue"
"Windows: $([Environment]::OSVersion.Version) $((Get-CimInstance Win32_OperatingSystem).Caption) $env:PROCESSOR_ARCHITECTURE"
Get-CimInstance Win32_VideoController | ForEach-Object { "Grafik: $($_.Name) $($_.DriverVersion) $($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution)" }
Add-Type -Name M -Namespace W -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr MonitorFromPoint(long p, uint f);'
$mon = [W.M]::MonitorFromPoint(0, 1)
function Versuch($name, $exe, [string[]]$a) {
  "-------- $name"
  $p = Start-Process $exe $a -PassThru -NoNewWindow -RedirectStandardError f.err -RedirectStandardOutput f.out
  if (-not $p.WaitForExit(12000)) { $p.Kill(); "abgebrochen nach 12 s" }
  Get-Content f.err | Where-Object { $_ -match "D3D11|d3d11|gfxcapture|ddagrab|VIDEO|Platz|frame=|rror|ail" } | Select-Object -First 14
  "Code $($p.ExitCode)"
}
$out = "-an", "-frames:v", "60", "-vf", "hwdownload,format=bgra,scale=320:-2", "-f", "null", "-"
foreach ($way in "gfxcapture=hmonitor=${mon}:max_framerate=60", "ddagrab=framerate=60") {
  Versuch "wie ausgeliefert: $way" ohne/ffmpeg.exe (@("-hide_banner", "-loglevel", "verbose", "-f", "lavfi", "-i", $way) + $out)
  Versuch "mit Hilfs-DLL: $way" mit/ffmpeg.exe (@("-hide_banner", "-loglevel", "verbose", "-stats", "-f", "lavfi", "-i", $way) + $out)
}
foreach ($d in 0, 1, 2) { Versuch "Adapter $d" ohne/ffmpeg.exe @("-hide_banner", "-loglevel", "verbose", "-init_hw_device", "d3d11va=x:$d", "-f", "lavfi", "-i", "color", "-frames:v", "1", "-f", "null", "-") }
exit 0
