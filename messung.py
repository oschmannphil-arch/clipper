import subprocess, time, collections, statistics as st, ctypes
def run(fps, cfr):
    z = time.time() + 0.3
    src = f"testsrc2=s=320x180:r={fps},realtime"
    a = ["ffmpeg","-v","error","-copyts","-use_wallclock_as_timestamps","1","-f","lavfi","-i",src,"-t","9","-vf",f"settb=1/1000000,setpts=PTS-{z:.6f}/TB,trim=start=0"]
    if cfr:
        o = subprocess.run(a+["-fps_mode","cfr","-r",str(fps),"-f","framemd5","-"],capture_output=True,text=True).stdout
        m = [l.split(",")[-1].strip() for l in o.splitlines() if l and l[0] != "#"][fps:]
        return f"{fps} fps in der Datei: {len(m)} Bilder, doppelt hintereinander {sum(x==y for x,y in zip(m,m[1:]))}"
    o = subprocess.run(a+["-fps_mode","passthrough","-enc_time_base","1/1000000","-f","framemd5","-"],capture_output=True,text=True).stdout
    t = [int(l.split(",")[2])/1000 for l in o.splitlines() if l and l[0] != "#"][fps:]
    d = [b-a for a,b in zip(t,t[1:])]
    if not d: return "leer " + o[:200]
    return f"{fps} fps Ankunft: Soll {1000/fps:.1f} ms, Streuung {st.pstdev(d):.2f}, min {min(d):.1f}, max {max(d):.1f}, Verteilung {sorted(collections.Counter(round(x) for x in d).items())}"
for fps in (60, 120):
    print(run(fps, False), flush=True); print(run(fps, True), flush=True)
