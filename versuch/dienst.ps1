# Schaltet auf diesem Wegwerf-Testrechner Dienste einzeln ab, bis die Aufnahme mit 0x80070422 scheitert.
param([int]$part, [int]$of)
$ff = (Get-Item mit/ffmpeg.exe).FullName
function Probe {
    $p = Start-Process $ff '-v error -init_hw_device d3d11va=x -f lavfi -i gfxcapture=monitor_idx=0 -frames:v 1 -f null -' -PassThru -NoNewWindow -RedirectStandardError err.txt
    if (-not $p.WaitForExit(9000)) { $p.Kill(); return 'haengt' }
    $all = Get-Content err.txt -Raw
    if ($all -match '0x[0-9A-Fa-f]{8}\)') { return $Matches[0].TrimEnd(')') }
    if ($p.ExitCode -ne 0) { return "Fehler $($p.ExitCode) $($all -replace '\s+', ' ')".Substring(0, 90) }
    'geht'
}
"MESSUNG Windows $([Environment]::OSVersion.Version) $((Get-CimInstance Win32_OperatingSystem).Caption)"
$before = Get-Service | Where-Object Status -EQ Running | ForEach-Object Name
"MESSUNG ohne Aenderung: $(Probe)"
$new = Get-Service | Where-Object { $_.Status -eq 'Running' -and $_.Name -notin $before } | ForEach-Object Name
"MESSUNG dadurch gestartet: $($new -join ', ')"
$first = 'camsvc', 'CaptureService', 'StateRepository', 'AppXSvc', 'TokenBroker', 'UserManager', 'FrameServer', 'FrameServerMonitor', 'GraphicsPerfSvc', 'DispBrokerDesktopSvc', 'DisplayEnhancementService',
    'ClipSVC', 'LicenseManager', 'InstallService', 'Appinfo', 'WpnService', 'cbdhsvc', 'BcastDVRUserService', 'DsSvc', 'TimeBrokerSvc', 'SystemEventsBroker', 'DevicesFlowUserSvc', 'SharedRealitySvc', 'perceptionsimulation', 'PushToInstall', 'WbioSrvc', 'SensorService', 'AppReadiness', 'PcaSvc', 'DPS', 'Themes', 'UxSms', 'CoreMessagingRegistrar'
$skip = 'RpcSs|RpcEptMapper|DcomLaunch|LSM|SamSs|BrokerInfrastructure|Dhcp|Dnscache|nsi|netprofm|NlaSvc|mpssvc|BFE|EventLog|PlugPlay|Power|ProfSvc|gpsvc|CryptSvc|LanmanWorkstation|Winmgmt|Schedule|WinDefend|TrustedInstaller|actions|hosted|Azure|Guest|vmic|hv|Docker|provjob|WinRM|TermService|Kdc|Netlogon|iphlpsvc|WinHttp|KeyIso|Netman'
$rest = Get-Service | Where-Object { $_.Name -notmatch $skip -and $_.Name -notin $first -and $_.StartType -ne 'Disabled' } | ForEach-Object Name
$list = @($first + $rest); $clock = [Diagnostics.Stopwatch]::StartNew(); $tried = 0
for ($i = $part; $i -lt $list.Count; $i += $of) {
    if ($clock.Elapsed.TotalMinutes -gt 6) { "MESSUNG Zeit um bei $i von $($list.Count)"; break }
    $s = Get-Service $list[$i] -ErrorAction Ignore; if (-not $s) { continue }
    $mode = $s.StartType; $ran = $s.Status -eq 'Running'
    & sc.exe config $s.Name start= disabled *> $null; if ($LASTEXITCODE -ne 0) { if ($list[$i] -in $first) { "MESSUNG $($s.Name) laesst sich nicht abschalten" }; continue }
    if ($ran) { $stop = Start-Process sc.exe "stop $($s.Name)" -PassThru -NoNewWindow -RedirectStandardOutput nul.txt; [void]$stop.WaitForExit(3000); Start-Sleep -Milliseconds 400 }
    $r = Probe; $tried++
    if ($r -ne 'geht' -or $list[$i] -in $first) { "MESSUNG $($s.Name) aus ($mode, lief $ran, jetzt $((Get-Service $s.Name).Status)): $r" }
    & sc.exe config $s.Name start= $(@{ Automatic = 'auto'; Manual = 'demand'; AutomaticDelayedStart = 'delayed-auto' }["$mode"] ?? 'demand') *> $null
    if ($r -ne 'geht') { "MESSUNG   $($s.Name) wieder an, ohne Neustart: $(Probe)" }
    if ($ran) { Start-Process sc.exe "start $($s.Name)" -NoNewWindow -Wait -RedirectStandardOutput nul.txt }
}
"MESSUNG fertig, $tried Dienste in $([int]$clock.Elapsed.TotalSeconds) s"
