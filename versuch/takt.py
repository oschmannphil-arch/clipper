# Passt der Zeitstempel jedes Bildes zu dem, was darauf zu sehen ist?
import subprocess, time, statistics as st, os, glob, sys
F = glob.glob('C:/ProgramData/chocolatey/lib/ffmpeg/**/ffmpeg.exe', recursive=True)[0]; P = F.replace('ffmpeg.exe', 'ffprobe.exe'); M = 'mit/ffmpeg.exe'
ABOVE, NORMAL, BELOW = 0x8000, 0x20, 0x4000
def run(hogs, prio, rate):
    way, new = f'dda {rate}', 0
    game = subprocess.Popen(['uhr.exe', str(hogs)], stdout=subprocess.PIPE, text=True); hwnd = game.stdout.readline().strip(); time.sleep(1.5)
    source = f'ddagrab=framerate={rate}:dup_frames=0'
    zero = time.time() + 0.2
    if new: stamp = f"settb=1/1000000,setpts='st(1,time(0)-T);st(0,if(gt(ld(1),ld(0)+1),ld(1),min(ld(0)+2e-5,ld(1))));(T+ld(0)-{zero:.6f})/TB',trim=start=0"
    else: stamp = f'settb=1/1000000,setpts=(time(0)-{zero:.6f})/TB,trim=start=0'
    args = [M, '-v', 'error', '-y', '-init_hw_device', 'd3d11va=x', '-copyts'] + ([] if new else ['-r', '60']) + ['-f', 'lavfi', '-i', source, '-vf', stamp + ',hwdownload,format=bgra,format=yuv420p'] \
        + ['-c:v', 'libx264', '-preset', 'superfast', '-tune', 'zerolatency', '-threads', '4', '-b:v', '18M', '-fps_mode', 'vfr'] + (['-enc_time_base', '1:60'] if new else []) + ['-t', '9', '-f', 'mpegts', 'o.ts']
    ff = subprocess.Popen(args, creationflags=prio)
    try: ff.wait(25)
    except subprocess.TimeoutExpired: ff.kill(); ff.wait()
    game.kill(); game.wait()
    pts = [float(x.split(',')[0]) for x in subprocess.run([P, '-v', 'error', '-select_streams', 'v', '-show_entries', 'frame=pts_time', '-of', 'csv=p=0', 'o.ts'], capture_output=True, text=True).stdout.split() if x]
    raw = subprocess.run([F, '-v', 'error', '-i', 'o.ts', '-vf', 'scale=16:1:flags=area,format=gray', '-fps_mode', 'passthrough', '-f', 'rawvideo', '-'], capture_output=True).stdout
    c = [sum((raw[16 * i + b] > 127) << b for b in range(16)) for i in range(len(raw) // 16)]
    both = [(p, x) for p, x in zip(pts, c)][30:]
    lag = [(p * 1000 - x) for p, x in both]; base = lag[0]; lag = [(l - base + 32768) % 65536 - 32768 for l in lag]
    step = [abs(lag[i + 1] - lag[i]) for i in range(len(lag) - 1)]
    span = both[-1][0] - both[0][0]; fresh = sum(1 for i in range(1, len(both)) if both[i][1] != both[i - 1][1])
    q = sorted(step)
    print(f"MESSUNG {way:8} last={hogs} prio={ {ABOVE:'hoch',NORMAL:'normal',BELOW:'niedrig'}[prio]:7} {'NEU' if new else 'ALT'}: bilder/s={len(both)/span:5.1f} neu/s={fresh/span:5.1f} "
          f"sprung mittel={st.mean(step):5.1f} p95={q[int(len(q)*.95)]:5.1f} p99={q[int(len(q)*.99)]:5.1f} ms, >12ms: {100*sum(s > 12 for s in step)/len(step):4.1f}% versatz-streuung={st.pstdev(lag):5.1f} ms", flush=True)

# In welchem Takt fragt ddagrab ab? Mit Kopien kommt jede Abfrage einzeln an.
import re
for rate in (120, 240, 500):
    out = subprocess.run([M, '-hide_banner', '-init_hw_device', 'd3d11va=x', '-f', 'lavfi', '-i', f'ddagrab=framerate={rate}', '-vf', 'showinfo', '-t', '5', '-f', 'null', '-'], capture_output=True, text=True).stderr
    t = [float(x) * 1000 for x in re.findall(r'pts_time:([\d.]+)', out)][20:]; d = sorted(b - a for a, b in zip(t, t[1:]))
    print(f"MESSUNG Takt {rate}: {len(t) / (t[-1] - t[0]) * 1000:.0f} Abfragen/s, Abstand mittel {st.mean(d):.1f} p50 {d[len(d)//2]:.1f} p95 {d[int(len(d)*.95)]:.1f} max {d[-1]:.1f} ms, ueber 16,7 ms: {sum(x > 16.7 for x in d)}", flush=True)
for repeat in range(2):
    for hogs in (0, os.cpu_count()):
        for rate in (500, 120):
            try: run(hogs, ABOVE, rate)
            except Exception as e: print('MESSUNG Fehler', rate, hogs, repr(e), flush=True)
