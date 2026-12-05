#!/usr/bin/env python3
"""Tauri E2E against the real backend stack under Xvfb (:99).

Strategy (kiosk-faithful, robust to flaky xdotool key delivery):
- type TEST01 with `xdotool type` (proven reliable: all chars always land)
- click action buttons with the mouse. Verify/Capture/Submit share the same
  blue (#3b82f6) background, so each frame is a single screenshot+analysis:
  the largest blue connected component gives the button, and its cropped
  white-on-blue label is OCR'd to know which step we are on
  ("Capture Photo" vs "Submit") without mistaking video pixels for a button
- camera step is "live" only when the yellow auto-cancel countdown exists;
  it is rendered after getUserMedia resolves, so it proves the stream opened
- click Capture, wait for the blue button label to become "Submit" (preview),
  click Submit, then stop on the verdict: pale-green success box OR the
  pink/dark-red error toast (e.g. "Faces do not match." is still a verdict)
- stage timings are wall-clock deltas around those clicks

Both termini are honest: with v4l2src missing, getUserMedia rejects and the
run records the camera-error path; with it present, the full capture ->
preview -> submit -> verdict path is timed.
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

_v4l = sh(["gst-inspect-1.0", "v4l2src"])
res["pre"] = {
    "backend_checkRoll_TEST01": curl("http://localhost:5003/admin/checkRoll?rollNumber=TEST01"),
    "frontend_1420": curl("http://localhost:1420/"),
    "v4l2src": ("present" if _v4l.returncode == 0 else "MISSING"),
    "v4l2src_filename": next((ln.split("Filename", 1)[1].strip()
                              for ln in _v4l.stdout.splitlines()
                              if "Filename" in ln), None),
    "dev_video": sorted(str(p) for p in Path("/dev").glob("video*")),
}
print("pre:", json.dumps(res["pre"]), flush=True)

# One subprocess per frame: screenshot + pixel classification. The largest
# blue connected component is the active blue button (if any); we also count
# the toast/success/countdown background colours.
CAPTURE = r"""
import sys, json, numpy as np
from PIL import Image
import mss
path = sys.argv[1]
with mss.mss() as s:
    s.shot(mon=1, output=path)
a = np.array(Image.open(path).convert('RGB')).astype(int)
blue = ((abs(a[:,:,0]-59)<45)&(abs(a[:,:,1]-130)<45)&(abs(a[:,:,2]-246)<45))
pink = ((abs(a[:,:,0]-254)<14)&(abs(a[:,:,1]-226)<14)&(abs(a[:,:,2]-226)<14))
dred = ((a[:,:,0]>150)&(a[:,:,0]<220)&(a[:,:,1]<80)&(a[:,:,2]<80))
green = ((abs(a[:,:,0]-220)<14)&(abs(a[:,:,1]-252)<10)&(abs(a[:,:,2]-231)<14))
yellow = ((abs(a[:,:,0]-254)<10)&(abs(a[:,:,1]-249)<12)&(abs(a[:,:,2]-195)<20))
out = {"pink": int(pink.sum()), "darkred": int(dred.sum()),
       "green": int(green.sum()), "yellow": int(yellow.sum()),
       "blue_area": int(blue.sum())}
if out["blue_area"]:
    x0 = y0 = 0; x1 = y1 = 0; cx = cy = 0.0; area = out["blue_area"]
    try:
        import cv2
        num, labels, stats, cents = cv2.connectedComponentsWithStats(
            blue.astype('uint8'), 8)
        # Buttons are solid, wide, short rectangles sitting below the video
        # area. Prefer button-shaped components and, among them, the lowest
        # one, so a blue object inside the camera frame cannot win.
        cand = []
        for k in range(1, num):
            x, y, w, h, area = (int(v) for v in stats[k])
            if 18 <= h <= 90 and w >= 45 and w / max(h, 1) >= 1.2:
                fill = area / float(w * h)
                if fill >= 0.55:
                    cand.append((float(cents[k][1]), x, y, w, h, area))
        if cand:
            _, x, y, w, h, area = max(cand, key=lambda c: c[0])
        else:
            idx = 1 + int(np.argmax(stats[1:, 4]))
            x, y, w, h, area = (int(v) for v in stats[idx])
        x0, y0, x1, y1 = x, y, x + w, y + h
        cx, cy = x + w / 2.0, y + h / 2.0
    except Exception:
        # numpy-only fallback (no cv2): dense horizontal rows are the button.
        rows = blue.sum(axis=1)
        runs, s = [], None
        for yy, v in enumerate(rows):
            if v >= 45 and s is None:
                s = yy
            elif v < 45 and s is not None:
                runs.append((s, yy)); s = None
        if s is not None:
            runs.append((s, len(rows)))
        cand = []
        for yy0, yy1 in runs:
            xs = np.where(blue[yy0:yy1].any(axis=0))[0]
            if not len(xs):
                continue
            w = int(xs.max() - xs.min() + 1); h = yy1 - yy0
            if 18 <= h <= 90 and w >= 45 and w / max(h, 1) >= 1.2:
                cand.append((yy1, int(xs.min()), yy0, w, h))
        if cand:
            _, x0, y0, w, h = max(cand)
            x1, y1 = x0 + w, y0 + h
        else:
            ys, xs = np.where(blue)
            x0, y0, x1, y1 = int(xs.min()), int(ys.min()), int(xs.max()), int(ys.max())
        cx, cy = (x0 + x1) / 2.0, (y0 + y1) / 2.0
    out.update(bx0=x0, by0=y0, bx1=x1, by1=y1, cx=cx, cy=cy, area=int(area))
print(json.dumps(out))
"""

# Crop the detected button, turn white label -> black on white, then OCR.
BUTTON = r"""
import sys
from PIL import Image
x0, y0, x1, y1 = (int(v) for v in sys.argv[2:6])
pad = 5
im = Image.open(sys.argv[1]).convert('L')
c = im.crop((max(0, x0-pad), max(0, y0-pad),
             min(im.width, x1+pad), min(im.height, y1+pad)))
bw = c.point(lambda p: 0 if p > 170 else 255)
bw = bw.resize((bw.width*3, bw.height*3))
bw.save(sys.argv[6])
"""

def frame(path):
    r = subprocess.run([VENV_PY, "-c", CAPTURE, path],
                       capture_output=True, text=True, timeout=30, env=ENV)
    try:
        return json.loads(r.stdout.strip().splitlines()[-1])
    except Exception:
        return {}

def button_text(png, a):
    if not a.get("bx1"):
        return ""
    out = png + ".btn.png"
    try:
        subprocess.run([VENV_PY, "-c", BUTTON, png, str(a["bx0"]), str(a["by0"]),
                        str(a["bx1"]), str(a["by1"]), out],
                       capture_output=True, text=True, timeout=20, env=ENV)
        r = subprocess.run(["tesseract", out, "stdout", "--psm", "7"],
                           capture_output=True, text=True, timeout=30)
        return " ".join(r.stdout.lower().split())
    except Exception:
        return ""

# Bottom strip of the full screenshot, upscaled for OCR. The preview step's
# Submit button has NO solid fill (App.css defines .capture-button but no
# .submit-button rule, so it renders as a default grey button), which is why
# the blue-blob detector cannot see it. A cropped strip + tesseract TSV word
# boxes locate it precisely instead. The crop is screenshot-relative (full
# width, bottom 38%%): window-geometry crops empirically miss the button row
# while this exact crop reads Submit@92 / Cancel@90.
STRIP_SNIP = r"""
import sys, json
from PIL import Image
im = Image.open(sys.argv[1])
w, h = im.size
y0 = int(h*0.62)
c = im.crop((0, y0, w, h))
c.resize((c.width*2, c.height*2)).save(sys.argv[2])
print(json.dumps({"y0": y0}))
"""

def submit_word(png):
    """Find the Submit button via bottom-strip crop + tesseract TSV.

    Requires BOTH "submit" and "cancel" words (they are adjacent in the
    button row) so a single-word misread can never trigger a blind click.
    Returns (word, x, y) in screenshot coords, or ("", None, None)."""
    try:
        strip = png + ".strip.png"
        r = subprocess.run([VENV_PY, "-c", STRIP_SNIP, png, strip],
                           capture_output=True, text=True, timeout=20, env=ENV)
        y0 = json.loads(r.stdout.strip().splitlines()[-1])["y0"]
        import os as _os
        if not _os.path.exists(strip):
            return "", None, None
        r = subprocess.run(["tesseract", strip, "stdout", "--psm", "6", "tsv"],
                           capture_output=True, text=True, timeout=30)
        sub = can = None
        for line in r.stdout.splitlines()[1:]:
            parts = line.split("\t")
            if len(parts) < 12 or parts[0] != "5":
                continue
            try:
                left, top, w, h = (int(parts[6]), int(parts[7]),
                                   int(parts[8]), int(parts[9]))
                word = parts[11].strip().lower()
            except ValueError:
                continue
            if w > 10 and word.startswith("submit"):
                sub = (left, top, w, h)
            elif w > 10 and word.startswith("cancel"):
                can = (left, top, w, h)
        if sub is None or can is None:
            return "", None, None
        left, top, w, h = sub
        return ("submit", (left + w / 2.0) / 2.0, y0 + (top + h / 2.0) / 2.0)
    except Exception:
        return "", None, None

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
gw, gh = (m.get("geo") or "800x600").lower().split("x")
gw, gh = int(gw), int(gh)
res["stages"]["geometry"] = geo.strip().replace("\n", " ")
time.sleep(4)  # let first paint + webkit settle
f0 = str(OUTDIR / "e2e-tauri-0-enter-roll.png")
a0 = frame(f0)
print("enter-roll frame:", a0, flush=True)
txt0 = ocr_text(f0)
res["stages"]["enter_roll_seen"] = "Identiscan" in txt0
res["stages"]["enter_roll_button"] = button_text(f0, a0)

# ---- type roll (reliable path) ----
sh(["xdotool", "windowfocus", "--sync", wid])
time.sleep(0.5)
t_type = time.time()
sh(["xdotool", "type", "TEST01"])
time.sleep(0.8)
f1 = str(OUTDIR / "e2e-tauri-1-typed.png")
a1 = frame(f1)
txt1 = ocr_text(f1)
typed_ok = "TEST01" in txt1.replace("O", "0").replace(" ", "")
res["stages"]["typed"] = {"t_s": round(time.time() - t_type, 2), "blue": a1,
                          "text_has_roll": typed_ok,
                          "button": button_text(f1, a1)}
print("typed:", a1, "roll seen:", typed_ok, flush=True)
assert a1.get("area", 0) > 3000, "Verify button did not enable (no blue blob)"
vx, vy = a1["cx"], a1["cy"]
res["stages"]["verify_xy"] = [round(vx), round(vy)]

# ---- click Verify, then drive the real app stage by stage ----
rss_cpu = []
events = []
sh(["xdotool", "windowfocus", "--sync", wid])
time.sleep(0.3)
t_enter = time.time()
click(vx, vy)
events.append({"ev": "clicked Verify", "t_s": 0.0})
print("clicked Verify", flush=True)

CAMERA_SETTLE = 2.0      # let the first v4l2 frame reach videoWidth (Electron/Tauri 0x0 race)
BLUE_MIN = 1200
t_camera_step = t_camera = t_capture = t_preview = t_submit = t_result = None
state = "camera"
capture_retries = 0
last_button = ""
last_strip = 0.0
i = 0
t_end = t_enter + 45
while time.time() < t_end:
    t = time.time() - t_enter
    fp = str(OUTDIR / f"e2e-tauri-b{i:02d}.png")
    a = frame(fp)
    blue_ok = a.get("area", 0) > BLUE_MIN
    toast = a.get("pink", 0) > 8000 and a.get("darkred", 0) > 300
    success = a.get("green", 0) > 5000 and not blue_ok and a.get("yellow", 0) < 1500
    countdown = a.get("yellow", 0) > 3000

    if success:
        t_result = time.time()
        events.append({"ev": "success box", "t_s": round(t, 2)})
        print("success box", flush=True)
        break
    if toast:
        t_result = time.time()
        events.append({"ev": "toast", "t_s": round(t, 2),
                       "state": state})
        print("toast in state", state, flush=True)
        break

    if state == "camera":
        # Camera step painted: the wide enter-roll Verify button becomes the
        # narrow Capture button (checkRoll has returned). This is the metric
        # comparable with the other clients' "enter -> camera step".
        if blue_ok and t_camera_step is None and (a["bx1"] - a["bx0"]) < 300:
            t_camera_step = time.time()
            events.append({"ev": "camera step painted",
                           "t_s": round(t_camera_step - t_enter, 2)})
        if countdown and blue_ok:
            t_camera = time.time()
            events.append({"ev": "camera live (countdown + Capture)",
                           "t_s": round(t_camera - t_enter, 2)})
            print("camera live", flush=True)
            # A user waits for the preview before tapping; this also avoids
            # the shared React capture race where videoWidth is still 0.
            time.sleep(CAMERA_SETTLE)
            fs = str(OUTDIR / f"e2e-tauri-capture{i:02d}.png")
            a = frame(fs)
            if a.get("area", 0) <= BLUE_MIN:
                i += 1
                continue
            last_button = button_text(fs, a)
            events.append({"ev": "capture button", "text": last_button,
                           "t_s": round(time.time() - t_enter, 2)})
            click(a["cx"], a["cy"])
            t_capture = time.time()
            events.append({"ev": "clicked Capture + PREVIEW_WAIT",
                           "t_s": round(t_capture - t_enter, 2)})
            print("clicked Capture", last_button, flush=True)
            state = "preview"
            i += 1
            continue
    elif state == "preview":
        # The preview Submit button has no solid fill (unstyled default
        # grey), so the blue-blob detector cannot see it. Locate the word
        # via bottom-strip crop + tesseract TSV (throttled: ~1 strip OCR
        # per second; each costs ~1 burst frame).
        word, sx, sy = ("", None, None)
        if time.time() - last_strip > 1.0:
            word, sx, sy = submit_word(fp)
            last_strip = time.time()
            if word and word != last_button:
                events.append({"ev": "button word seen", "text": word,
                               "t_s": round(t, 2)})
                print("button now:", word, flush=True)
        if word == "submit" and sx is not None:
            t_preview = time.time()
            events.append({"ev": "preview ready (Submit) + RESULT_WAIT",
                           "t_s": round(t_preview - t_enter, 2)})
            click(sx, sy)
            t_submit = time.time()
            events.append({"ev": "clicked Submit",
                           "t_s": round(t_submit - t_enter, 2)})
            print("clicked Submit", flush=True)
            state = "verdict"
            i += 1
            continue
        # If the 0x0 capture race swallowed the first click, the camera
        # step stays up with its countdown and solid blue Capture button;
        # retry once or twice.
        if (blue_ok and t_capture is not None
                and time.time() - t_capture > 3.0 and capture_retries < 2):
            retry_label = button_text(fp, a)
            if "capture" in retry_label:
                events.append({"ev": "capture retry", "text": retry_label,
                               "t_s": round(t, 2)})
                click(a["cx"], a["cy"])
                t_capture = time.time()
                capture_retries += 1
                print("capture retry", flush=True)

    rss, cpu, n = sample_tree(p.pid)
    rss_cpu.append((round(t, 2), rss, cpu, n))
    i += 1
    time.sleep(0.05)

res["stages"]["burst_frames"] = i
res["stages"]["events"] = events
if rss_cpu:
    res["stages"]["rss_mean_kb"] = round(sum(r[1] for r in rss_cpu) / len(rss_cpu))
    res["stages"]["rss_max_kb"] = max(r[1] for r in rss_cpu)
    res["stages"]["cpu_mean_pct"] = round(sum(r[2] for r in rss_cpu) / len(rss_cpu), 2)
    res["stages"]["cpu_max_pct"] = round(max(r[2] for r in rss_cpu), 2)

def delta(a, b):
    return round(b - a, 3) if a is not None and b is not None else None

res["stages"].update({
    "enter_to_camera_step_s": delta(t_enter, t_camera_step),
    "enter_to_camera_s": delta(t_enter, t_camera),
    "capture_click_to_preview_s": delta(t_capture, t_preview),
    "submit_click_to_result_s": delta(t_submit, t_result),
    "camera_live": t_camera is not None,
    "preview_reached": t_preview is not None,
    "result_reached": t_result is not None,
    "capture_retries": capture_retries,
})

# ---- final state screenshot + verdict text ----
fout = str(OUTDIR / "e2e-tauri-2-final.png")
fa = frame(fout)
final_txt = ocr_text(fout)
res["stages"]["final_text"] = final_txt.replace("\n", " | ")[:300]
# The dark-red error toast is small at 1x and tesseract misses it on the
# full frame. Crop the top band and OCR it at 3x, and keep the pixel check
# as independent evidence.
toast_txt = ""
try:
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
toast_pixels = fa.get("pink", 0) > 8000 and fa.get("darkred", 0) > 300
camera_unavailable = (t_camera is None and
                      (toast_pixels or "could not access camera" in (toast_txt + final_txt).lower()))
first_toast = next((e["t_s"] for e in events if e["ev"] == "toast"), None)
res["stages"]["final_toast"] = {
    "text": toast_txt or None,
    "pink_px": fa.get("pink"),
    "darkred_px": fa.get("darkred"),
    "green_px": fa.get("green"),
}
res["stages"]["camera_capability"] = {
    "get_user_media": ("rejected" if camera_unavailable
                       else ("granted" if t_camera is not None else "unknown")),
    "gst_v4l2src": res["pre"]["v4l2src"],
    "v4l2src_filename": res["pre"]["v4l2src_filename"],
    "device_nodes": res["pre"]["dev_video"],
    "verify_to_camera_s": delta(t_enter, t_camera),
    "verify_to_error_s": first_toast,
    "evidence": toast_txt or ("toast pixels" if toast_pixels else None),
    "reason": (None if not camera_unavailable else
               ("v4l2src is present, so WebKitGTK denied getUserMedia before "
                "opening the device: the media permission request is not "
                "handled/allowed by the Tauri app")
               if res["pre"]["v4l2src"] == "present" else
               ("WebKitGTK's GStreamer has no v4l2src plugin, so "
                "getUserMedia cannot open /dev/video0 even though the node "
                "exists")),
}
markers = res["stages"].setdefault("final_markers", [])
if camera_unavailable:
    markers.append("Could not access camera")
if t_camera is not None:
    markers.append("camera live")
if t_preview is not None:
    markers.append("preview")
if t_result is not None:
    markers.append("result")
for key in ("Attendance marked", "Could not access camera", "Timeout",
            "Student not found", "Verification failed", "Faces do not match",
            "No face found", "Failed to mark attendance"):
    if key.lower() in (final_txt + " " + toast_txt).lower() and key not in markers:
        markers.append(key)
print("result text:", res["stages"]["final_toast"]["text"], flush=True)
print("stage timings:", {k: res["stages"][k] for k in (
    "enter_to_camera_s", "capture_click_to_preview_s",
    "submit_click_to_result_s")}, flush=True)
print("final markers:", markers, flush=True)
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
