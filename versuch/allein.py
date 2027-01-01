import sys, time
from windows_capture import DxgiDuplicationSession
# Nur der ddagrab-Weg, ohne andere Aufnahmen daneben: Wie lange hält eine Verbindung im Vollbild?
start, wait = time.time() - float(sys.argv[1]), float(sys.argv[2])
session, lives, frames, born, errors = None, [], 0, 0, {}
time.sleep(max(0, start + 6 - time.time()))
while time.time() - start < 16:
    try:
        if session is None:
            session, born, frames = DxgiDuplicationSession(1), time.time(), 0
        if session.acquire_frame(100) is not None:
            frames += 1
    except Exception as e:
        errors[str(e)[:60]] = errors.get(str(e)[:60], 0) + 1
        if session is not None:
            lives.append((round(born - start, 2), round(time.time() - born, 2), frames))
        session = None
        time.sleep(wait)
if session is not None:
    lives.append((round(born - start, 2), round(time.time() - born, 2), frames, "lebt noch"))
print(f"{len(lives)} Verbindungen (Beginn, Dauer, Bilder):", lives[:6], "...", lives[-3:], errors, flush=True)
import os; os._exit(0)
