# Kommt 0x80070422, wenn CaptureService beim Anmelden abgeschaltet war? Und reicht danach Einschalten und neu Anmelden?
Add-Type -AssemblyName System.Web
$word = [guid]::NewGuid().ToString() + 'aA1!'; $secret = ConvertTo-SecureString $word -AsPlainText -Force
icacls . /grant "*S-1-1-0:(OI)(CI)F" /T | Out-Null
$uhr = Start-Process ./uhr.exe 0 -PassThru -RedirectStandardOutput uhr.txt; Start-Sleep 2
function Lage { (Get-Service CaptureService* | ForEach-Object { "$($_.Name)=$($_.Status)/$($_.StartType)" }) -join ', ' }
function Probe($wer, $who) {
    Remove-Item err.txt, lauf.txt -ErrorAction Ignore
    Set-Content lauf.cmd "@`"$PWD\mit\ffmpeg.exe`" -v error -init_hw_device d3d11va=x -f lavfi -i gfxcapture=monitor_idx=0 -frames:v 3 -f null - 2> `"$PWD\err.txt`"`r`n@echo Ende %errorlevel% > `"$PWD\lauf.txt`""
    $more = @{}; if ($who) { $more = @{ Credential = $who; LoadUserProfile = $true } }
    $p = Start-Process cmd.exe "/c `"$PWD\lauf.cmd`"" -PassThru -WorkingDirectory $PWD @more
    for ($i = 0; $i -lt 30 -and -not (Test-Path lauf.txt); $i++) { Start-Sleep -Milliseconds 500 }
    $lage = Lage; if (-not $p.HasExited) { & taskkill /F /T /PID $p.Id *> $null }
    $all = "$(Get-Content err.txt -Raw -ErrorAction Ignore)"; $code = "$(Get-Content lauf.txt -ErrorAction Ignore)"
    $found = [regex]::Match($all, '[^\n]*0x[0-9A-Fa-f]{8}.')
    $text = if ($found.Success) { $found.Value.Trim() } elseif ($code) { $code + ($all -replace '\s+', ' ') } else { 'keine Bilder in 15 s' }
    'MESSUNG ' + $wer + ' | ' + $text.Substring(0, [Math]::Min(170, $text.Length)) + ' | ' + $lage
}
function Konto($name) { New-LocalUser $name -Password $secret | Out-Null; Add-LocalGroupMember -SID S-1-5-32-545 -Member $name; [pscredential]::new("$env:COMPUTERNAME\$name", $secret) }
"MESSUNG Windows $([Environment]::OSVersion.Version) $((Get-CimInstance Win32_OperatingSystem).Caption)"
Probe 'ich, Dienst an' $null
$eins = Konto 'eins'; Probe 'Konto eins, angemeldet mit Dienst an' $eins
"MESSUNG abschalten: $(& sc.exe config CaptureService start= disabled | Out-String)".Trim()
Probe 'ich, Dienst erst danach aus' $null
$zwei = Konto 'zwei'; Probe 'Konto zwei, angemeldet mit Dienst aus' $zwei
"MESSUNG einschalten: $(& sc.exe config CaptureService start= demand | Out-String)".Trim()
Probe 'Konto zwei, Dienst wieder an' $zwei
Start-Sleep 8
Probe 'Konto zwei, neu angemeldet' $zwei
$drei = Konto 'drei'; Probe 'Konto drei, angemeldet mit Dienst wieder an' $drei
$uhr.Kill()
