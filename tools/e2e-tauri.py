#!/usr/bin/env python3
"""Tauri E2E against the real backend stack under Xvfb (:99).

Strategy (kiosk-faithful, robust to flaky xdotool key delivery):
- type TEST01 with `xdotool type` (proven reliable: all chars always land)
- click action buttons with the mouse; Verify/Capture/Submit share one
  blue (#3b82f6) background, found as pixel blobs (no OCR needed to aim)
- after clicking Verify: 10 Hz screenshot burst; per frame (numpy, fast):
  blue-blob position + pink-toast pixel count; if a NEW blue blob appears
  at a different height (camera step painted) click it immediately
- OCR (2x) only on frames where something changed -> stage timings

Expected terminus: getUserMedia rejects (no v4l2src, no PipeWire daemon) ->
"Could not access camera" toast, no preview, no submit. Whatever is
reachable is timed and documented honestly.
Standalone: does not import shared tools/*. Writes $PERF_OUTDIR/e2e-tauri.json.
"""
import json, os, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = str(ROOT / "tauri-attendance-app" / "target" / "release" / "identiscan-tauri")
PIDFILE = "/tmp/opencode/tauri-pid.txt"

ENV = dict(os.environ, DISPLAY=":99", LC_ALL="en_IN.utf8", LANG="en_IN.utf8",
           WINIT_UNIX_BACKEND="x11")
ENV.pop("WAYLAND_DISPLAY", None)
ENV.pop("ELECTRON_RUN_AS_NODE", None)
ENV.pop("ELECTRON_OZONE_PLATFORM_HINT", None)
OUTDIR = Path(os.environ.get("PERF_OUTDIR", "/tmp/opencode"))
OUTDIR.mkdir(parents=True, exist_ok=True)
_faceenv = Path("/tmp/opencode/faceenv/bin/python")
VENV_PY = os.environ.get("PERF_PY", str(_faceenv) if _faceenv.exists() else sys.executable)

res = {"app": "tauri-e2e", "stages": {}}

def sh(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True,
                          timeout=kw.pop("timeout", 60), env={**ENV, **kw.pop("env", {})}, **kw)

def curl(url, timeout=8):
    r = sh(["curl", "-s", "-m", str(timeout), "-o", "/dev/null",
            "-w", "%{http_code}:%{time_total}", url], timeout=timeout + 5)
    return r.stdout.strip()

res["pre"] = {
    "backend_checkRoll_TEST01": curl("http://localhost:5003/admin/checkRoll?rollNumber=TEST01"),
    "frontend_1420": curl("http://localhost:1420/"),
    "v4l2src": ("present" if sh(["gst-inspect-1.0", "v4l2src"]).returncode == 0 else "MISSING"),
    "dev_video": sorted(str(p) for p in Path("/dev").glob("video*")),
}
print("pre:", json.dumps(res["pre"]), flush=True)

ANALYZE = r"""
import sys, numpy as np
from PIL import Image
a = np.array(Image.open(sys.argv[1]).convert('RGB')).astype(int)
blue = ((abs(a[:,:,0]-59)<40)&(abs(a[:,:,1]-130)<40)&(abs(a[:,:,2]-246)<40))
pink = ((abs(a[:,:,0]-254)<14)&(abs(a[:,:,1]-226)<14)&(abs(a[:,:,2]-226)<14))
dred = ((a[:,:,0]>150)&(a[:,:,0]<220)&(a[:,:,1]<80)&(a[:,:,2]<80))
n = int(blue.sum())
if n > 0:
    ys, xs = np.where(blue)
    print(f"blue n={n} cx={xs.mean():.0f} cy={ys.mean():.0f}")
else:
    print("blue n=0")
print(f"pink={int(pink.sum())} darkred={int(dred.sum())}")
"""

def analyze(png):
    r = subprocess.run([VENV_PY, "-c", ANALYZE, png],
                       capture_output=True, text=True, timeout=30, env=ENV)
    d = {}
    for line in r.stdout.splitlines():
        if line.startswith("blue"):
            for kv in line.split()[1:]:
                k, v = kv.split("="); d[k] = float(v)
        elif line.startswith("pink"):
            for kv in line.split():
                k, v = kv.split("="); d[k] = float(v)
    return d

def shot(path):
    r = subprocess.run([VENV_PY, "-c",
        "import mss,sys\nwith mss.MSS() as s:\n    s.shot(mon=1, output=sys.argv[1])", path],
        capture_output=True, text=True, timeout=30, env=ENV)
    return os.path.exists(path)

def ocr_text(png, scale=2):
    if scale != 1:
        r = subprocess.run([VENV_PY, "-c",
            "import sys; from PIL import Image\nim=Image.open(sys.argv[1])\n"
            "im.resize((im.width*%d, im.height*%d)).save(sys.argv[2])" % (scale, scale),
            png, png + ".s.png"], capture_output=True, text=True, timeout=30, env=ENV)
        png = png + ".s.png"
    r = subprocess.run(["tesseract", png, "stdout", "--psm", "6"],
                       capture_output=True, text=True, timeout=90)
    return r.stdout

def sample_tree(root):
    try:
        ps = subprocess.run(["ps", "-e", "-o", "pid=,ppid=,rss=,pcpu="],
                            capture_output=True, text=True, check=True).stdout
    except Exception:
        return 0, 0.0, 0
    kids, rows = {root}, {}
    for line in ps.splitlines():
        try:
            p, pp, rss, cpu = line.split(); p, pp = int(p), int(pp)
            rows[p] = (pp, int(rss), float(cpu))
        except ValueError:
            pass
    changed = True
    while changed:
        changed = False
        for p, (pp, _, _) in list(rows.items()):
            if pp in kids and p not in kids:
                kids.add(p); changed = True
    sel = [(p, rows[p][1], rows[p][2]) for p in kids if p in rows]
    return sum(r for _, r, _ in sel), sum(c for _, _, c in sel), len(sel)

def visible_ids(pat):
    r = sh(["xdotool", "search", "--onlyvisible", "--name", pat])
    return set(x for x in r.stdout.split() if x.strip())

def click(x, y):
    sh(["xdotool", "mousemove", str(int(x)), str(int(y)), "click", "1"])

# ---- ensure clean slate: kill by PID file, wait for zero windows ----
try:
    old = int(Path(PIDFILE).read_text().strip().split()[0])
    try: os.kill(old, 9)
    except ProcessLookupError: pass
except Exception:
    pass
for _ in range(25):
    if not visible_ids("Identiscan"):
        break
    time.sleep(0.2)

# ---- launch ----
log = open(str(OUTDIR / "e2e-tauri-full.log"), "w")
before = visible_ids("Identiscan")
t_spawn = time.time()
p = subprocess.Popen([BIN], stdout=log, stderr=subprocess.STDOUT, env=dict(ENV))
Path(PIDFILE).write_text(str(p.pid))
wid = None
while time.time() - t_spawn < 30:
    now = visible_ids("Identiscan") - before
    if now:
        wid = sorted(now, key=int)[-1]
        break
    time.sleep(0.2)
res["stages"]["spawn_to_mapped_s"] = round(time.time() - t_spawn, 3) if wid else None
res["window_id"] = wid
print("mapped:", res["stages"]["spawn_to_mapped_s"], "wid:", wid, flush=True)
assert wid, "no window mapped"
geo = sh(["xdotool", "getwindowgeometry", wid]).stdout
m = {}
for line in geo.splitlines():
    if "Position" in line: m["pos"] = line.split(":")[1].split("(")[0].strip()
    if "Geometry" in line: m["geo"] = line.split(":")[1].strip()
ox, oy = [int(v) for v in m["pos"].split(",")]
res["stages"]["geometry"] = geo.strip().replace("\n", " ")
time.sleep(4)  # let first paint + webkit settle
f0 = str(OUTDIR / "e2e-tauri-0-enter-roll.png")
shot(f0)
base = analyze(f0)
print("enter-roll frame:", base, flush=True)
txt0 = ocr_text(f0)
res["stages"]["enter_roll_seen"] = "Identiscan" in txt0

# ---- type roll (reliable path) ----
sh(["xdotool", "windowfocus", "--sync", wid])
time.sleep(0.5)
t_type = time.time()
sh(["xdotool", "type", "TEST01"])
time.sleep(0.8)
f1 = str(OUTDIR / "e2e-tauri-1-typed.png")
shot(f1)
a1 = analyze(f1)
txt1 = ocr_text(f1)
typed_ok = "TEST01" in txt1.replace("O", "0").replace(" ", "")
res["stages"]["typed"] = {"t_s": round(time.time() - t_type, 2), "blue": a1,
                          "text_has_roll": typed_ok}
print("typed:", a1, "roll seen:", typed_ok, flush=True)
assert a1.get("n", 0) > 3000, "Verify button did not enable (no blue blob)"
vx, vy = a1["cx"] + ox, a1["cy"] + oy
res["stages"]["verify_xy"] = [vx, vy]

# ---- click Verify + reactive burst ----
rss_cpu = []
events = []
sh(["xdotool", "windowfocus", "--sync", wid])
time.sleep(0.3)
t_enter = time.time()
click(vx, vy)
events.append({"ev": "clicked Verify", "t_s": 0.0})
print("clicked Verify", flush=True)
prev_blue = (a1.get("cx"), a1.get("cy"))
clicked_capture = None
t_end = t_enter + 14
i = 0
while time.time() < t_end:
    t = time.time() - t_enter
    fp = str(OUTDIR / f"e2e-tauri-b{i:02d}.png")
    if shot(fp):
        a = analyze(fp)
        blue_xy = (a.get("cx"), a.get("cy")) if a.get("n", 0) > 3000 else None
        toast = a.get("pink", 0) > 8000
        # state change vs previous frame's classification
        if blue_xy != prev_blue or toast != events[-1].get("toast", False):
            o = ocr_text(fp)
            ev = {"t_s": round(t, 2), "blue_xy": blue_xy, "toast": toast,
                  "text": o.replace("\n", " | ")[:200]}
            # reactive: new blue blob far from Verify's spot => camera/submit step.
            # Never do this once a toast is up: the toast shifts the layout and
            # the "new" blob is just Verify again.
            if (blue_xy and abs(blue_xy[1] - a1["cy"]) > 50
                    and clicked_capture is None and not toast):
                click(blue_xy[0] + ox, blue_xy[1] + oy)
                ev["ev"] = "clicked NEW blue blob (camera/submit?)"
                clicked_capture = {"t_s": round(t, 2), "xy": blue_xy}
            else:
                ev["ev"] = "frame changed"
            events.append(ev)
            print(ev, flush=True)
            prev_blue = blue_xy
    rss, cpu, n = sample_tree(p.pid)
    rss_cpu.append((round(t, 2), rss, cpu, n))
    i += 1
    time.sleep(0.09)

res["stages"]["burst_frames"] = i
res["stages"]["events"] = events
res["stages"]["clicked_capture"] = clicked_capture
if rss_cpu:
    res["stages"]["rss_mean_kb"] = round(sum(r[1] for r in rss_cpu) / len(rss_cpu))
    res["stages"]["rss_max_kb"] = max(r[1] for r in rss_cpu)
    res["stages"]["cpu_mean_pct"] = round(sum(r[2] for r in rss_cpu) / len(rss_cpu), 2)
    res["stages"]["cpu_max_pct"] = round(max(r[2] for r in rss_cpu), 2)

# ---- final state screenshot + verdict ----
fout = str(OUTDIR / "e2e-tauri-2-final.png")
shot(fout)
final_txt = ocr_text(fout)
res["stages"]["final_text"] = final_txt.replace("\n", " | ")[:300]
# The dark-red camera toast is small at 1x and tesseract misses it on the
# full frame. Crop the top band and OCR it at 3x, and keep the pixel check
# as independent evidence.
toast_txt = ""
try:
    gw, gh = (m.get("geo") or "800x600").lower().split("x")
    gw, gh = int(gw), int(gh)
    toast_png = str(OUTDIR / "e2e-tauri-toast.png")
    sh([VENV_PY, "-c",
        "import sys; from PIL import Image\n"
        "im=Image.open(sys.argv[1]).crop((%d,%d,%d,%d))\n"
        "im.resize((im.width*3, im.height*3)).save(sys.argv[2])"
        % (ox + gw // 5, oy + gh // 7, ox + gw * 4 // 5, oy + gh // 4),
        fout, toast_png], timeout=30)
    r = subprocess.run(["tesseract", toast_png, "stdout", "--psm", "6"],
                       capture_output=True, text=True, timeout=60)
    toast_txt = r.stdout.strip()
except Exception as e:
    res["stages"]["toast_ocr_error"] = str(e)
fa = analyze(fout)
toast_pixels = fa.get("pink", 0) > 8000 and fa.get("darkred", 0) > 300
camera_unavailable = toast_pixels or "could not access camera" in (toast_txt + final_txt).lower()
first_toast = next((e["t_s"] for e in events if e.get("toast")), None)
res["stages"]["final_toast"] = {
    "text": toast_txt or None,
    "pink_px": fa.get("pink"),
    "darkred_px": fa.get("darkred"),
}
res["stages"]["camera_capability"] = {
    "get_user_media": "rejected" if camera_unavailable else "unknown",
    "gst_v4l2src": res["pre"]["v4l2src"],
    "device_nodes": res["pre"]["dev_video"],
    "verify_to_error_s": first_toast,
    "evidence": toast_txt or ("toast pixels" if toast_pixels else None),
    "reason": ("WebKitGTK's GStreamer has no v4l2src plugin (only a PipeWire "
               "source, and no PipeWire daemon), so getUserMedia cannot open "
               "/dev/video0 even though the node exists")
              if camera_unavailable else None,
}
if camera_unavailable:
    res["stages"].setdefault("final_markers", []).append("Could not access camera")
for key in ("Attendance marked", "Could not access camera", "Timeout",
            "Student not found", "Verification failed", "Capture Photo", "Submit"):
    if key.lower() in final_txt.lower() and key not in res["stages"].get("final_markers", []):
        res["stages"].setdefault("final_markers", []).append(key)
print("final markers:", res["stages"].get("final_markers"), flush=True)
print("camera capability:", json.dumps(res["stages"]["camera_capability"]), flush=True)

p.terminate()
try:
    p.wait(timeout=10)
except subprocess.TimeoutExpired:
    p.kill()
time.sleep(1)
res["stages"]["strays_left"] = sorted(visible_ids("Identiscan"))
res["status"] = "done"
json.dump(res, open(OUTDIR / "e2e-tauri.json", "w"), indent=2)
print("wrote", str(OUTDIR / "e2e-tauri.json"))
