#!/usr/bin/env python3
"""Full client E2E against the REAL backend (mongo-memory + node API + dlib flask).

Flow per app: launch -> type TEST01 -> Enter -> wait stable (camera step,
times real checkRoll round trip) -> click blue button (Capture) -> wait stable
(preview, times real V4L2 capture) -> click blue button (Submit) -> wait stable
(result toast, times real dlib compare). States verified with tesseract OCR.

Usage: e2e-clients.py rune|electron  (needs Xvfb :99, xdotool, tesseract;
  screenshots need mss+PIL+numpy: PERF_PY env or a venv with them installed)
"""
import os, re, subprocess, sys, time
from pathlib import Path
if len(sys.argv) != 2 or sys.argv[1] not in ("rune", "electron"):
    sys.exit("usage: e2e-clients.py rune|electron")
APP = sys.argv[1]
ROOT = Path(__file__).resolve().parent.parent
RUNE_BIN = str(ROOT / "rune-attendance-app" / "target" / "release" / "identiscan-rune")
ELECTRON_BIN = str(ROOT / "my-electron-app" / "node_modules" / "electron" / "dist" / "electron")
EAPP_DIR = os.environ.get("EAPP_DIR", "/tmp/opencode/eapp")  # instrumented copy, see tools/PERF_REPORT.md section 5
OUTDIR = Path(os.environ.get("PERF_OUTDIR", "/tmp/opencode"))
OUTDIR.mkdir(parents=True, exist_ok=True)
_faceenv = Path("/tmp/opencode/faceenv/bin/python")
VENV_PY = os.environ.get("PERF_PY", str(_faceenv) if _faceenv.exists() else sys.executable)
try:
    subprocess.run([VENV_PY, "-c", "import mss, PIL, numpy"],
                   capture_output=True, check=True, timeout=60)
except Exception:
    sys.exit(f"screenshot helper python ({VENV_PY}) needs mss, pillow, numpy: "
             "pip install mss pillow numpy, or set PERF_PY to a python that has them")
import shutil
def need_exe(path, hint):
    if not Path(path).is_file():
        sys.exit(f"missing executable: {path} ({hint})")
need_exe(RUNE_BIN if APP == "rune" else ELECTRON_BIN,
         "build it first, see tools/PERF_REPORT.md section 5")
ENV = dict(os.environ, DISPLAY=":99", LC_ALL="en_IN.utf8", LANG="en_IN.utf8",
           WINIT_UNIX_BACKEND="x11", WAYLAND_DISPLAY="")
ENV.pop("ELECTRON_RUN_AS_NODE", None)
ENV.pop("ELECTRON_OZONE_PLATFORM_HINT", None)
NAME = "Identiscan" if APP == "rune" else "Vite"
TAG = str(OUTDIR / f"e2e-{APP}")
POLL, POLL2, POLL3 = (str(OUTDIR / f"e2e-poll{n}.png") for n in ("", "2", "3"))
TYPECHECK = str(OUTDIR / "e2e-typecheck.png")

def sh(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, timeout=60,
                          env={**ENV, **kw.pop("env", {})}, **kw)

def shot(path):
    subprocess.run([VENV_PY, "-c", "import mss,sys; mss.MSS().shot(mon=1, output=sys.argv[1])", path],
                   capture_output=True, timeout=30, env=ENV)

def snap_hash(path):
    import hashlib
    from PIL import Image
    return hashlib.md5(Image.open(path).convert("RGB").tobytes()).hexdigest()

def ocr(path):
    r = subprocess.run(["tesseract", path, "stdout"], capture_output=True, text=True, timeout=60)
    return r.stdout

def find_blue_button(path):
    """Lowest button-shaped solid-blue component in the bottom two-thirds.

    The live photo can contain blue objects, so the raw bbox of all blue
    pixels is not the button: it once spanned 175x330 (room content), the
    click landed mid-photo, and the countdown expired into Timeout twice.
    Buttons are solid, wide, short, and sit below the photo, so split blue
    rows into runs and keep runs 18-90 px tall, >=45 px wide, aspect >= 1.2;
    the lowest run wins. Returns full-frame (xmin, xmax, ymin, ymax).
    """
    from PIL import Image
    import numpy as np
    im = Image.open(path).convert("RGB")
    a = np.asarray(im)
    h = a.shape[0]
    region = a[h // 3:, :, :]
    r, g, b = region[:, :, 0].astype(int), region[:, :, 1].astype(int), region[:, :, 2].astype(int)
    mask = (b > 140) & (b - r > 40) & (b - g > 10)
    rows = mask.sum(axis=1)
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
        xs = np.where(mask[yy0:yy1].any(axis=0))[0]
        if not len(xs):
            continue
        w = int(xs.max() - xs.min() + 1); hh = yy1 - yy0
        if 18 <= hh <= 90 and w >= 45 and w / max(hh, 1) >= 1.2:
            cand.append((yy1, int(xs.min()), w, hh))
    if not cand:
        return None
    yy1, x0, w, hh = max(cand)  # lowest run bottom wins; tuples order by yy1
    return (x0, x0 + w, yy1 - hh + h // 3, yy1 + h // 3)

def get_geom(wid):
    r = sh(["xdotool", "getwindowgeometry", wid]).stdout
    m = re.search(r"Position:\s*(\d+),(\d+).*Geometry:\s*(\d+)x(\d+)", r, re.S)
    if m:
        return tuple(map(int, m.groups()))
    return (0, 0, 500, 760)

GEOM = (0, 0, 500, 760)

def crop_window(src, app):
    """Crop screenshot to the app window via live geometry."""
    from PIL import Image
    im = Image.open(src)
    gx, gy, gw, gh = GEOM
    im.crop((gx, gy, gx + gw, gy + gh)).save(src)

def wait_change_from(ref_hash, timeout=20, interval=0.3):
    """Fast first-change wait (countdown ticking defeats stability waits)."""
    t0 = time.time()
    while time.time() - t0 < timeout:
        res_samples.append(sample_tree(p.pid)[:2])
        shot(str(POLL))
        crop_window(str(POLL), APP)
        if snap_hash(str(POLL)) != ref_hash:
            return round(time.time() - t0, 2)
        time.sleep(interval)
    return None

def wait_stable_cropped(timeout=45):
    """Stability wait on the cropped window; caller must mask the countdown."""
    hashes, t0, first = [], time.time(), None
    while time.time() - t0 < timeout:
        shot(str(POLL))
        crop_window(str(POLL), APP)
        h = snap_hash(str(POLL))
        if hashes and h != hashes[-1] and first is None:
            first = round(time.time() - t0, 2)
        hashes.append(h)
        if len(hashes) >= 4 and len(set(hashes[-4:])) == 1:
            return first, round(time.time() - t0, 2)
        time.sleep(0.5)
    return first, None

def sample_tree(root):
    """Whole-PID-tree RSS (KB) + CPU (% of one core, may exceed 100 across
    procs). Same sampler as tools/e2e-tauri.py so E2E working-phase resources
    are comparable across clients."""
    try:
        ps = subprocess.run(["ps", "-e", "-o", "pid=,ppid=,rss=,pcpu="],
                            capture_output=True, text=True, check=True).stdout
    except Exception:
        return 0, 0.0, 0
    kids, rows = {root}, {}
    for line in ps.splitlines():
        try:
            pr, pp, rss, cpu = line.split(); pr, pp = int(pr), int(pp)
            rows[pr] = (pp, int(rss), float(cpu))
        except ValueError:
            pass
    changed = True
    while changed:
        changed = False
        for pr, (pp, _, _) in list(rows.items()):
            if pp in kids and pr not in kids:
                kids.add(pr); changed = True
    sel = [(pr, rows[pr][1], rows[pr][2]) for pr in kids if pr in rows]
    return sum(r for _, r, _ in sel), sum(c for _, _, c in sel), len(sel)

# (rss_kb, cpu_pct) per poll iteration, Enter -> verdict.
res_samples = []

def existing_ids(name_pat):
    r = sh(["xdotool", "search", "--name", name_pat])
    return set(x for x in r.stdout.split() if x.strip())

def wait_new_window(name_pat, before, timeout=30):
    t0 = time.time()
    while time.time() - t0 < timeout:
        now = existing_ids(name_pat) - before
        vis = set()
        for wid in now:
            r = sh(["xdotool", "search", "--onlyvisible", "--name", name_pat])
            vis.update(x for x in r.stdout.split() if x.strip())
        got = now & vis
        if got:
            return sorted(got)[0], round(time.time() - t0, 2)
        time.sleep(0.2)
    return None, None

def launch():
    if APP == "rune":
        return subprocess.Popen(
            [RUNE_BIN],
            stdout=open(f"{TAG}.log", "w"), stderr=subprocess.STDOUT, env=ENV)
    if not Path(EAPP_DIR, "main.js").is_file():
        sys.exit(f"instrumented Electron copy missing at {EAPP_DIR}: build it first, see tools/PERF_REPORT.md section 5 (cp tools/eapp-perf-main.js ...)")
    return subprocess.Popen(
        [ELECTRON_BIN,
         ".", "--no-sandbox", "--ozone-platform=x11", "--user-data-dir=" + str(OUTDIR / "eprofile-e2e")],
        cwd=EAPP_DIR, stdout=open(f"{TAG}.log", "w"),
        stderr=subprocess.STDOUT, env=ENV)

before = existing_ids(NAME)
p = launch()

def finish(status):
    """Write the E2E JSON, stop the app, exit 0 on full runs, 2 on skips."""
    import json
    if res_samples:
        out["working_rss_mean_kb"] = round(sum(r for r, _ in res_samples) / len(res_samples))
        out["working_rss_max_kb"] = max(r for r, _ in res_samples)
        out["working_cpu_mean_pct"] = round(sum(c for _, c in res_samples) / len(res_samples), 2)
        out["working_cpu_max_pct"] = max(c for _, c in res_samples)
        out["working_samples"] = len(res_samples)
    out["status"] = status
    json.dump(out, open(f"{TAG}-e2e.json", "w"), indent=2)
    print("E2E:", json.dumps(out, indent=2))
    p.terminate()
    try:
        p.wait(timeout=5)
    except Exception:
        p.kill()
    subprocess.run(["pkill", "-x", "electron" if APP == "electron" else "identiscan-rune"],
                   capture_output=True)
    raise SystemExit(0 if status == "done" else 2)

wid, dt_map = wait_new_window(NAME, before, 30)
if wid is None:
    out = {"app": APP, "spawn_to_mapped_s": None}
    finish("no-window")
out = {"app": APP, "spawn_to_mapped_s": dt_map}
GEOM = get_geom(wid)
out["window_geometry"] = GEOM
print("geometry:", GEOM, flush=True)
sh(["xdotool", "windowfocus", "--sync", wid])

shot(f"{TAG}-0-enter-roll.png")
crop_window(f"{TAG}-0-enter-roll.png", APP)
h0 = snap_hash(f"{TAG}-0-enter-roll.png")
# Warm up tesseract NOW (first call loads models, ~5-10 s) — the kiosk's
# 10 s auto-cancel countdowns start after Enter, so keep the hot path lean.
_warm = ocr(f"{TAG}-0-enter-roll.png")
# Type the roll and VERIFY it landed (OCR the roll display) before Enter —
# focus on bare Xvfb is occasionally flaky; retry focus+type up to 3x.
typed_ok = False
for attempt in range(3):
    sh(["xdotool", "windowfocus", "--sync", wid])
    time.sleep(0.3)
    sh(["xdotool", "type", "TEST01"])
    time.sleep(0.8)
    shot(str(TYPECHECK))
    crop_window(str(TYPECHECK), APP)
    if "TEST01" in ocr(str(TYPECHECK)).replace("TESTO1", "TEST01"):
        typed_ok = True
        break
    # clear any partial input with a few Backspaces, then retry
    for _ in range(8):
        sh(["xdotool", "key", "BackSpace"])
    time.sleep(0.3)
out["typed_ok"] = typed_ok
print("typed_ok:", typed_ok, flush=True)
sh(["xdotool", "key", "Return"])
t_enter = time.time()
dt_cam = wait_change_from(h0, timeout=15)
out["enter_to_camera"] = {"first_change_s": dt_cam, "note": "typing + checkRoll round trip + step transition"}
print("enter first change:", dt_cam, flush=True)
t_camera = time.time()  # camera-step 10 s countdown starts ~here
# ACT FAST: one OCR (~2 s on the cropped shot) to confirm the camera step,
# then click Capture immediately.
shot(f"{TAG}-1-camera.png")
crop_window(f"{TAG}-1-camera.png", APP)
text = ocr(f"{TAG}-1-camera.png")
out["camera_state"] = "camera-step" if "Align your face" in text else text[:100].replace("\n", " | ")
print("camera state:", out["camera_state"], flush=True)
box = find_blue_button(f"{TAG}-1-camera.png")
print("capture box:", box, flush=True)
if box is None:
    out["camera_state"] = out.get("camera_state", "unknown")
    out["capture_to_preview"] = "skipped (no blue button found on camera step)"
    out["submit_to_result"] = "skipped"
    finish("no-capture-button")
sh(["xdotool", "mousemove", "--window", wid, str((box[0]+box[1])//2), str((box[2]+box[3])//2), "click", "1"])
t_cap_click = time.time()
# Fast hash-change detect (0.3 s polls), OCR only to label each new screen.
# Busy screens ("Capturing…") are skipped: keep waiting for the next change.
preview_state, dt_prev, shot_at = "unknown", None, None
ref = snap_hash(f"{TAG}-1-camera.png")
t_prev0 = time.time()
while time.time() - t_prev0 < 30:
    ch = wait_change_from(ref, timeout=30 - (time.time() - t_prev0), interval=0.3)
    if ch is None:
        preview_state = "TIMEOUT waiting for preview"
        break
    shot(str(POLL2))
    crop_window(str(POLL2), APP)
    ref = snap_hash(str(POLL2))
    text = ocr(str(POLL2))
    flat = text.replace("\n", " ")
    print("  poll:", flat[:100], flush=True)
    m = re.search(r"(\d+\s*x\s*\d+|Demo frame|KB|Submit)", flat)
    if m:
        preview_state, dt_prev, shot_at = ("preview: " + m.group(1)), round(time.time() - t_cap_click, 2), f"{TAG}-2-preview.png"
        import shutil
        shutil.copy(str(POLL2), shot_at)
        break
    if "Timeout" in flat or "Enter your roll" in flat:
        preview_state = "LOST: " + flat[:80]
        break
    # else: busy screen — keep waiting (ref already updated past it)
out["capture_to_preview"] = {"click_to_preview_s": dt_prev, "preview_label": preview_state}
print("capture->preview:", dt_prev, "|", preview_state, flush=True)

preview_shot = f"{TAG}-2-preview.png"
box2 = find_blue_button(preview_shot) if Path(preview_shot).exists() else None
print("submit box:", box2, flush=True)
if box2 and "Timeout" not in preview_state and "LOST" not in preview_state:
    sh(["xdotool", "mousemove", "--window", wid, str((box2[0]+box2[1])//2), str((box2[2]+box2[3])//2), "click", "1"])
    t_sub = time.time()
    result_state, dt_res, ref = "unknown", None, snap_hash(f"{TAG}-2-preview.png")
    t_res0 = time.time()
    while time.time() - t_res0 < 40:
        ch = wait_change_from(ref, timeout=40 - (time.time() - t_res0), interval=0.3)
        if ch is None:
            result_state = "TIMEOUT waiting for result"
            break
        shot(str(POLL3))
        crop_window(str(POLL3), APP)
        ref = snap_hash(str(POLL3))
        text = ocr(str(POLL3))
        flat = text.replace("\n", " ")
        m = re.search(r"(No face.*|Attendance marked.*|Checkout successful.*|Already.*|No check-in.*|Wait for.*|Could not.*|Timeout)", flat)
        if m:
            result_state = m.group(1)
            dt_res = round(time.time() - t_sub, 2)
            import shutil
            shutil.copy(str(POLL3), f"{TAG}-3-result.png")
            break
        # else busy screen ("Submitting…") — keep waiting past it
    out["submit_to_result"] = {"click_to_result_s": dt_res, "result": result_state}
    print("submit->result:", dt_res, "|", result_state, flush=True)
else:
    out["submit_to_result"] = f"skipped ({preview_state})"

finish("done")
