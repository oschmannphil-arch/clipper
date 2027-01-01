import collections, sys, threading, time
from windows_capture import DxgiDuplicationSession, WindowsCapture
# Je Sekunde: wie viele Bilder kamen und ob sie Menü (blau) oder Szenario (rot) zeigen.
start, hwnd = time.time() - float(sys.argv[2]), int(sys.argv[1])
seen = collections.defaultdict(lambda: collections.defaultdict(collections.Counter))
notes = collections.defaultdict(list)

def count(name, image):
    blue, green, red = (int(v) for v in image[image.shape[0] // 4, image.shape[1] // 4][:3])
    color = "blau" if blue > red + 40 else "rot" if red > blue + 40 else "anders"
    seen[name][int(time.time() - start)][color] += 1

def modern(name, **source):
    capture = WindowsCapture(draw_border=None, **source)
    @capture.event
    def on_frame_arrived(frame, control):
        count(name, frame.frame_buffer)
    @capture.event
    def on_closed():
        notes[name].append("geschlossen")
    try:
        capture.start_free_threaded()
    except Exception as e:
        notes[name].append(str(e))

def duplication(name):
    session = None
    while time.time() - start < 10.5:
        try:
            session = session or DxgiDuplicationSession(1)
            frame = session.acquire_frame(50)
            if frame is not None:
                count(name, frame.to_numpy())
        except Exception as e:
            notes[name].append(f"{time.time() - start:.1f}s {e}")
            session = None
            time.sleep(0.5)

modern("Fenster, seit dem Menue", window_hwnd=hwnd)
threading.Thread(target=duplication, args=["ddagrab-Weg, seit dem Menue"], daemon=True).start()
time.sleep(max(0, start + 6 - time.time()))
modern("Fenster, neu im Vollbild", window_hwnd=hwnd)
modern("Bildschirm, neu im Vollbild", monitor_index=1)
time.sleep(max(0, start + 10.5 - time.time()))
for name, rows in sorted(seen.items()):
    print(f"{name}: " + "  ".join(f"{s}:{','.join(f'{n}{c}' for c, n in row.items())}" for s, row in sorted(rows.items())))
for name, text in notes.items():
    print(name, "->", text[:3])
sys.stdout.flush()
import os; os._exit(0)
