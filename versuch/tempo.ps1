# Wie viele neue Bilder pro Sekunde schafft GDI, wie viele die Duplizierung des Bildschirms?
$ff = (Get-ChildItem C:/ProgramData/chocolatey/lib/ffmpeg -Recurse -Filter ffmpeg.exe)[0].FullName
mkdir mit | Out-Null; Copy-Item $ff mit
gcc -O1 -shared -o mit/d3d11.dll versuch/d3d11.c -ldxguid; gcc -O1 -o spiel.exe versuch/spiel.c -ld3d11 -ld3d12 -ldxgi -lgdi32
Add-Type @'
using System; using System.Runtime.InteropServices;
public class D { [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Ansi)] public struct M { [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string n; public short a, b, size, extra; public int fields, x, y, o, fo; public short c, d, yr, tt, col; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string f; public short lp; public int bpp, w, h, fl, hz, i1, i2, i3, i4, i5, i6, i7, i8; }
  [DllImport("user32.dll")] public static extern int ChangeDisplaySettingsA(ref M m, int f); [DllImport("user32.dll")] public static extern int EnumDisplaySettingsA(string n, int i, ref M m);
  public static int Set(int w, int h) { var m = new M(); m.size = (short)Marshal.SizeOf(typeof(M)); EnumDisplaySettingsA(null, -1, ref m); m.w = w; m.h = h; m.fields = 0x180000; return ChangeDisplaySettingsA(ref m, 0); } }
'@
function Messen($name, $arguments) {
    $out = & cmd /c "mit\ffmpeg.exe -hide_banner -benchmark $arguments -t 6 -fps_mode passthrough -f null - 2>&1" | Out-String
    $frames = [regex]::Matches($out, 'frame=\s*(\d+)') | Select-Object -Last 1; $cpu = [regex]::Match($out, 'utime=([\d.]+)s stime=([\d.]+)s rtime=([\d.]+)s')
    "MESSUNG $name bilder/s=$([math]::Round([int]$frames.Groups[1].Value / [double]$cpu.Groups[3].Value, 1)) cpu=$([math]::Round(100 * ([double]$cpu.Groups[1].Value + [double]$cpu.Groups[2].Value) / [double]$cpu.Groups[3].Value))% eines Kerns"
}
foreach ($size in @(@(1024,768), @(1920,1080), @(2560,1440))) {
    "MESSUNG == $($size -join 'x') Umstellen: $([D]::Set($size[0], $size[1]))"; Start-Sleep 2
    Add-Type -AssemblyName System.Windows.Forms; "MESSUNG Bildschirm jetzt $([System.Windows.Forms.SystemInformation]::PrimaryMonitorSize)"
    Messen 'GDI' '-f gdigrab -framerate 120 -i desktop'
    Messen 'GDI samt Umwandeln' '-f gdigrab -framerate 120 -i desktop -vf format=nv12'
    $env:AB = 1; $env:BIS = 20; $game = Start-Process ./spiel.exe 'flip randlos nichts Spiel' -PassThru; Start-Sleep 4
    Messen 'DDA neben Testspiel' '-init_hw_device d3d11va=x -f lavfi -i ddagrab=framerate=500:dup_frames=0'
    Stop-Process $game -ErrorAction Ignore
}
