param([int]$rounds)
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
$perMs = [Game]::Calibrate()
# ABBA: So trifft ein langsamer werdender Rechner beide gleich.
$order = @('AboveNormal', 'Normal', 'Normal', 'AboveNormal') * $rounds
foreach ($priority in $order) {
  Get-Process ffmpeg | ForEach-Object { $_.PriorityClass = $priority }
  Start-Sleep -Milliseconds 300
  "RUNDE $priority " + [Game]::Run(4, $perMs, 4)
}
