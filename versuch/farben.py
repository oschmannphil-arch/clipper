import collections, re, subprocess, sys
# Je Sekunde der Aufnahme: wie viele Bilder kamen und wie viele davon Menü (blau) oder Szenario (rot) zeigen.
r = subprocess.run([sys.argv[1], "-v", "info", "-copyts", "-i", sys.argv[2], "-fps_mode", "passthrough", "-vf", "scale=1:1,format=rgb24,showinfo", "-f", "rawvideo", "-"], capture_output=True)
times = [float(t) for t in re.findall(rb"pts_time:([\d.]+)", r.stderr)]
rows = collections.defaultdict(collections.Counter)
for i, t in enumerate(times):
    red, green, blue = r.stdout[i * 3:i * 3 + 3]
    rows[int(t)]["blau" if blue > red + 40 else "rot" if red > blue + 40 else "anders"] += 1
print("  ".join(f"{s}:{','.join(f'{n}{k}' for k, n in c.items())}" for s, c in sorted(rows.items())) or "keine Bilder")
