# Ein nachgestelltes Spiel (Hauptthread und Helfer, so schnell es geht) neben der CPU-Aufnahme von clipper.
param([int]$threads)
Add-Type -TypeDefinition @'
using System; using System.Collections.Generic; using System.Diagnostics; using System.Linq; using System.Threading;
public static class Game {
  static volatile bool stop;
  static double Work(int n) { double x = 1.0001; for (int i = 0; i < n; i++) x = Math.Sqrt(x * 1.7 + i); return x; }
  public static int Calibrate() { Work(5000000); var w = Stopwatch.StartNew(); Work(20000000); return (int)(20000000 / w.Elapsed.TotalMilliseconds); }
  // Jeder Thread rechnet je Bild rund 4 ms, danach warten alle aufeinander.
  public static string Run(int threads, int perMs, double seconds) {
    stop = false; var times = new List<double>();  var clock = Stopwatch.StartNew(); double last = 0;
    var barrier = new Barrier(threads, b => { double now = clock.Elapsed.TotalMilliseconds; times.Add(now - last); last = now; if (now > seconds * 1000) stop = true; });
    var list = Enumerable.Range(0, threads).Select(i => new Thread(() => { while (!stop) { Work(perMs * 4); barrier.SignalAndWait(); } })).ToList();
    list.ForEach(t => t.Start()); list.ForEach(t => t.Join());
    times = times.Skip(20).ToList(); var sorted = times.OrderByDescending(t => t).ToList();
    double low = 1000 / sorted.Take(Math.Max(1, sorted.Count / 100)).Average();
    return String.Format("{0,6:0} FPS, schlechteste 1 %: {1,5:0} FPS", 1000 * times.Count / times.Sum(), low);
  }
}
'@
$cores = [Environment]::ProcessorCount
"Kerne: $cores, $((Get-CimInstance Win32_Processor).Name)"
# In C:/ProgramData/chocolatey/bin liegt nur ein Starter.
$ffmpeg = (Get-ChildItem C:/ProgramData/chocolatey/lib/ffmpeg -Recurse -Filter ffmpeg.exe | Select-Object -First 1).FullName
& $ffmpeg -version | Select-Object -First 1
$text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($ffmpeg))
"NVENC verlangt Treiber: " + (([regex]'(?<=\x00)(610\.00|570\.0|551\.76|531\.61|522\.25|\(unknown\))(?=\x00)').Matches($text).Value -join ', ')
$perMs = [Game]::Calibrate()
"Rechenschritte je ms: $perMs"
$encode = '-c:v libx264 -preset superfast -tune zerolatency -threads 4 -b:v 12000k -maxrate 12000k -bufsize 12000k -g 120 -bf 0'
    foreach ($priority in 'ohne', 'AboveNormal', 'Normal', 'BelowNormal', 'ohne') {
      $p = $null
      if ($priority -ne 'ohne') {
        $p = Start-Process $ffmpeg -PassThru -NoNewWindow -RedirectStandardError err.txt -ArgumentList "-hide_banner -nostdin -loglevel error -stats_period 1 -progress p.txt -re -f lavfi -i testsrc2=s=1920x1080:r=60,format=yuv420p,loop=loop=-1:size=60 $encode -f null -"
        $p.PriorityClass = $priority
        Start-Sleep 3
      }
      $f0 = if ($p) { [int]((Get-Content p.txt | Select-String '^frame=' | Select-Object -Last 1) -replace '\D') }
      $c0 = if ($p) { $p.Refresh(); $p.TotalProcessorTime.TotalSeconds }
      $watch = [Diagnostics.Stopwatch]::StartNew()
      $result = [Game]::Run($threads, $perMs, 8)
      $s = $watch.Elapsed.TotalSeconds
      $extra = ''
      if ($p) {
        $p.Refresh(); $c1 = $p.TotalProcessorTime.TotalSeconds
        $f1 = [int]((Get-Content p.txt | Select-String '^frame=' | Select-Object -Last 1) -replace '\D')
        $extra = 'Aufnahme {0:0} Bilder/s, {1:0.00} Kerne' -f (($f1 - $f0) / $s), (($c1 - $c0) / $s)
        $p.Kill(); $p.WaitForExit()
      }
      "Spiel mit $threads Threads | {0,-12} | $result | $extra" -f $priority
      if (Get-Process ffmpeg -ErrorAction Ignore) { throw 'ffmpeg läuft noch' }
      Start-Sleep 1
    }
