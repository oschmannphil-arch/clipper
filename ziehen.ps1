# Liefert SHCreateDataObject mit vollen Pfaden aus verschiedenen Ordnern dieselbe Dateiliste wie der Explorer,
# und kommt sie nach SHDoDragDrop in einem fremden Programm an?
$env:PSModulePath = [Environment]::GetEnvironmentVariable("PSModulePath", "Machine")
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Windows.Forms; using System.Drawing; using System.Threading;
public static class Z {
  [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern IntPtr ILCreateFromPathW(string path);
  [ComImport, Guid("b63ea76d-1f85-456f-a19c-48159efa858b"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IShellItemArray { [PreserveSig] int BindToHandler(IntPtr bc, ref Guid handler, ref Guid iid, out IntPtr obj); }
  [DllImport("shell32.dll")] static extern int SHCreateShellItemArrayFromIDLists(uint n, IntPtr[] items, out IShellItemArray array);
  [DllImport("shell32.dll")] static extern int SHDoDragDrop(IntPtr hwnd, IntPtr data, IntPtr source, uint effect, out uint done);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  static IntPtr Data(string[] paths) {
    var ids = Array.ConvertAll(paths, ILCreateFromPathW);
    foreach (var id in ids) Console.WriteLine("Kennung da: " + (id != IntPtr.Zero));
    var iid = new Guid("0000010E-0000-0000-C000-000000000046"); var handler = new Guid("B8C0BD9F-ED24-455C-83E6-D5390C4FE8C4"); IntPtr obj; IShellItemArray array;
    Console.WriteLine("SHCreateShellItemArray: 0x{0:X}", SHCreateShellItemArrayFromIDLists((uint)ids.Length, ids, out array));
    Console.WriteLine("BindToHandler: 0x{0:X}", array.BindToHandler(IntPtr.Zero, ref handler, ref iid, out obj));
    return obj;
  }
  public static void Run(string[] paths) {
    var raw = Data(paths);
    var data = new DataObject(Marshal.GetObjectForIUnknown(raw));
    Console.WriteLine("Formate: " + string.Join(", ", data.GetFormats()));
    foreach (var f in data.GetFileDropList()) Console.WriteLine("Liste: " + f);
    var ready = new ManualResetEvent(false);
    var target = new Thread(() => {
      var w = new Form { Text = "Ziel", TopMost = true, StartPosition = FormStartPosition.Manual, Location = new Point(500, 100), Size = new Size(300, 300), AllowDrop = true };
      w.DragEnter += (s, e) => { Console.WriteLine("Erlaubt: " + e.AllowedEffect); e.Effect = DragDropEffects.Copy; };
      w.DragDrop += (s, e) => { foreach (var f in (string[])e.Data.GetData(DataFormats.FileDrop)) Console.WriteLine("Angekommen: " + f); w.Close(); };
      w.Shown += (s, e) => ready.Set(); Application.Run(w);
    }); target.SetApartmentState(ApartmentState.STA); target.IsBackground = true; target.Start(); ready.WaitOne();
    var source = new Form { Text = "Quelle", TopMost = true, StartPosition = FormStartPosition.Manual, Location = new Point(100, 100), Size = new Size(300, 300) };
    source.MouseDown += (s, e) => { uint done; int r = SHDoDragDrop(source.Handle, raw, IntPtr.Zero, 1, out done); Console.WriteLine("SHDoDragDrop: 0x{0:X}, Wirkung {1}", r, done); source.Close(); };
    source.Shown += (s, e) => new Thread(() => {
      Thread.Sleep(800); SetCursorPos(250, 250); Thread.Sleep(200); mouse_event(2, 0, 0, 0, UIntPtr.Zero); Thread.Sleep(400);
      for (int x = 250; x <= 650; x += 20) { SetCursorPos(x, 250); mouse_event(1, 1, 0, 0, UIntPtr.Zero); Thread.Sleep(30); }
      Thread.Sleep(400); mouse_event(4, 0, 0, 0, UIntPtr.Zero);
    }) { IsBackground = true }.Start();
    var guard = new System.Windows.Forms.Timer { Interval = 20000 }; guard.Tick += (s, e) => { Console.WriteLine("Zeit abgelaufen"); Environment.Exit(1); }; guard.Start();
    Application.Run(source); target.Join(3000);
  }
}
'@
$a = "$env:USERPROFILE\Videos\Clips\Test Spiel"; $b = "$env:USERPROFILE\Videos\Clips\Zweites"
mkdir $a, $b -Force | Out-Null
"eins" | Set-Content "$a\Sieg (2).mp4"; "zwei" | Set-Content "$b\Flucht.mp4"
[Z]::Run(@("$a\Sieg (2).mp4", "$b\Flucht.mp4"))
"Original noch da: $(Test-Path "$a\Sieg (2).mp4")"
