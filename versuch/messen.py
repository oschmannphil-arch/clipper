"""Nimmt das Testspiel gleichzeitig auf allen Wegen von clipper auf und schreibt je Sekunde, was zu sehen war.
b = Menü (blau), r = Spiel (rot), g = fremdes Fenster (grün), s = schwarz, a = anderes. 30r/16 heißt: 30 Bilder, 16 davon verschieden."""
import collections, ctypes, ctypes.wintypes as w, re, subprocess, sys, threading, time
user, gdi = ctypes.WinDLL("user32"), ctypes.WinDLL("gdi32")
user.GetForegroundWindow.restype = w.HWND
user.SetProcessDPIAware()
FF = "mit/ffmpeg.exe"
HWNDS = [w.HWND]; user.IsHungAppWindow.argtypes = HWNDS; user.GetWindowTextW.argtypes = [w.HWND, w.LPWSTR, ctypes.c_int]; user.GetClassNameW.argtypes = user.GetWindowTextW.argtypes
user.SetForegroundWindow.argtypes = HWNDS; user.IsIconic.argtypes = HWNDS

def color(frame, at):
    r, g, b = frame[at:at + 3]
    if max(r, g, b) < 25: return "s"
    top = max(r, g, b)
    return "b" if b == top and r < 60 and g < 60 else "r" if r == top and g < 60 and b < 60 else "g" if g == top and r < 60 and b < 60 else "a"

class Way:
    def __init__(self, name, source, start, steady=False):
        self.name, self.start, self.rows, self.values = name, start, collections.defaultdict(collections.Counter), collections.defaultdict(set)
        source = source if steady else ["-r", "30", "-f", "lavfi", "-i", source]
        chain = ("" if steady else "hwdownload,format=bgra,") + "scale=32:18:flags=area,format=rgb24"
        self.p = subprocess.Popen([FF, "-hide_banner", "-loglevel", "info", "-nostats", *([] if steady else ["-init_hw_device", "d3d11va=x"]), *source, "-an", "-fps_mode", "vfr", "-vf", chain, "-f", "rawvideo", "pipe:1"],
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL, bufsize=0)
        self.err = []
        threading.Thread(target=self.read, daemon=True).start(); threading.Thread(target=self.errors, daemon=True).start()
    def read(self):
        f = self.p.stdout
        while True:
            frame = b""
            while len(frame) < 1728:
                part = f.read(1728 - len(frame))
                if not part: return
                frame += part
            s = int(time.time() - self.start); mid = 3 * (9 * 32 + 16)
            self.rows[s][color(frame, mid)] += 1; self.values[s].add(frame)
    def errors(self):
        for line in self.p.stderr:
            line = line.decode("utf8", "replace").strip()
            if re.search(r"rror|ailed|closed|lost|timed|rozen|nvalid|not ", line) and "configuration" not in line: self.err.append(f"{time.time() - self.start:.1f}s {line[:150]}")
    def text(self):
        return "  ".join(f"{s}:" + ",".join(f"{n}{c}" for c, n in row.items()) + f"/{len(self.values[s])}" for s, row in sorted(self.rows.items())) or "kein Bild"

def case(api, art, was="nichts", extra=(), exe="spiel.exe", note="", cursor=(), alt=None, spaet=None):
    """extra: (Sekunde, Argumente für `spiel fremd`) oder (Sekunde, Funktion)."""
    title = f"Testspiel {api}"
    print(f"######## {api} {art} {was} {note}", flush=True)
    out = open("spiel.txt", "w+b"); start = time.time()
    game = subprocess.Popen([exe, api, art, was, title], stdout=out)
    while not (m := re.search(rb"hwnd=(\d+) (\d+)x(\d+)", open("spiel.txt", "rb").read())) and time.time() - start < 5: time.sleep(0.05)
    hwnd, W, H = (int(v) for v in m.groups())
    time.sleep(1)
    user.MonitorFromPoint.restype = ctypes.c_void_p
    mon = user.MonitorFromPoint(w.POINT(0, 0), 1)
    ways = [Way("Fenster   ", f"gfxcapture=hwnd={hwnd}:max_framerate=60:width={W}:height={H}:resize_mode=scale_aspect", start),
            Way("Bildschirm", f"gfxcapture=hmonitor={mon}:max_framerate=60:width={W}:height={H}:resize_mode=scale_aspect", start),
            Way("ddagrab   ", "ddagrab=framerate=500:dup_frames=0", start)]
    late = []  # Aufnahmen, die erst später beginnen
    if alt: ways, late = [], [(at, lambda at=at: Way(f"gdi ab {at}s ", ["-f", "gdigrab", "-framerate", "10", "-i", f"hwnd={hwnd}"], start, steady=True)) for at in alt]
    if spaet: late.append((spaet, lambda: Way(f"Fenster {spaet}s", f"gfxcapture=hwnd={hwnd}:max_framerate=60:width={W}:height={H}:resize_mode=scale_aspect", start)))
    state, todo, helpers, seen = [], sorted(extra, key=lambda e: e[0]), [], None
    while time.time() - start < 13.8:
        t = time.time() - start
        while todo and t > todo[0][0]:
            what = todo.pop(0)[1]
            if callable(what): what(hwnd)
            else: helpers.append(subprocess.Popen(["spiel.exe", "fremd", *what]))
        while late and t > late[0][0]: ways.append(late.pop(0)[1]())
        if cursor and cursor[0] < t < cursor[1]: user.SetCursorPos(200 + int(t * 100) % 400, 300)
        front = user.GetForegroundWindow(); text, cls = ctypes.create_unicode_buffer(80), ctypes.create_unicode_buffer(80)
        pid = w.DWORD(); user.GetWindowThreadProcessId(w.HWND(front), ctypes.byref(pid))
        user.GetWindowTextW(front, text, 80); user.GetClassNameW(front, cls, 80)
        now = (f"exklusiv={int(gdi.D3DKMTCheckExclusiveOwnership() & 0xff != 0)}", f"vorne={text.value}[{cls.value}]{'=hwnd' if front == hwnd else '=Spiel' if pid.value == game.pid else '=anderes Programm'}", "haengt" if user.IsHungAppWindow(hwnd) else "", "minimiert" if user.IsIconic(hwnd) else "")
        if now != seen: state.append(f"{t:.1f}s {' '.join(filter(None, now))}"); seen = now
        time.sleep(0.05)
    for way in ways: way.p.kill()
    for p in helpers + [game]: p.kill()
    for way in ways:
        print(f"{way.name} {way.text()}")
        for e in way.err[:4]: print("             !", e)
    print("Zustand   ", " | ".join(state[:12]))
    print("Spiel     ", " | ".join(l for l in open("spiel.txt", "rb").read().decode("latin1").splitlines() if not l.startswith("s=") or re.match(r"s=(4|8|12) ", l)), flush=True)
    time.sleep(0.7)

def click(hwnd):
    user.SetCursorPos(400, 300); user.mouse_event(2, 0, 0, 0, 0); user.mouse_event(4, 0, 0, 0, 0)

if __name__ == "__main__":
    api = sys.argv[1]
    tick = "spiel-haken.exe"
    sets = {
        "arten": [dict(art="randlos"), dict(art="voll", spaet=9), dict(art="voll", exe=tick, note="mit Haken", spaet=9), dict(art="voll", exe=tick, note="mit Haken, Maus bewegt", cursor=(8, 11))],
        "fenster": [dict(art="randlos", was="neufenster-da", cursor=(8, 11)), dict(art="randlos", was="neufenster-weg", cursor=(8, 11)), dict(art="randlos", was="minimiert"), dict(art="randlos", was="aufloesung")],
        "haengt": [dict(art="randlos", was="haengt", extra=[(8, click), (10, click)], cursor=(11.5, 13), spaet=12.3), dict(art="randlos", was="haengt-kurz", extra=[(8, click), (10, click)]),
                   dict(art="voll", was="haengt-kurz", extra=[(8, click), (10, click)]), dict(art="randlos", was="haengt", note="ohne Klick")],
        "wechsel": [dict(art=a, exe=e, extra=[(7, ("voll", "aktiv", "3"))], note="Alt+Tab " + e) for a, e in (("randlos", "spiel.exe"), ("voll", "spiel.exe"), ("voll", tick))],
        "gdi": [dict(art="randlos", alt=(1, 8)), dict(art="fenster", alt=(1, 8)), dict(art="voll", alt=(1, 8))],
    }
    for one in sets[sys.argv[2]]:
        try: case(api, **one)
        except Exception as e: print("FEHLER", repr(e), flush=True)
