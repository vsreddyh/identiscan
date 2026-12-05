#!/usr/bin/env python3
"""Electron E2E via CDP (trusted input + DOM state). Real backend on :5003.
Flow: launch -> type TEST01 -> Enter -> camera step -> CDP-click Capture ->
preview -> CDP-click Submit -> result toast. Times each transition.

Usage: e2e-electron-cdp.py [--fake-camera]   # fake device if no /dev/video0
"""
import argparse
import json, os, subprocess, sys, time, urllib.request
ap = argparse.ArgumentParser()
ap.add_argument("--fake-camera", action="store_true",
                help="pass Chromium --use-fake-device-for-media-stream instead of the real camera")
args = ap.parse_args()
try:
    import websocket
except ImportError:
    sys.exit("pip install websocket-client to run the CDP E2E")
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
ELECTRON_BIN = str(ROOT / "my-electron-app" / "node_modules" / "electron" / "dist" / "electron")
EAPP_DIR = os.environ.get("EAPP_DIR", "/tmp/opencode/eapp")  # instrumented copy, see tools/PERF_REPORT.md section 5
if not Path(EAPP_DIR, "main.js").is_file():
    sys.exit(f"instrumented Electron copy missing at {EAPP_DIR}: build it first, see tools/PERF_REPORT.md section 5 (cp tools/eapp-perf-main.js ...)")
if not Path(ELECTRON_BIN).is_file():
    sys.exit(f"missing Electron binary at {ELECTRON_BIN}: run (cd my-electron-app && npm install) first, see tools/PERF_REPORT.md section 5")
OUTDIR = Path(os.environ.get("PERF_OUTDIR", "/tmp/opencode"))
OUTDIR.mkdir(parents=True, exist_ok=True)
ENV = dict(os.environ, DISPLAY=":99", LC_ALL="en_IN.utf8", LANG="en_IN.utf8")
ENV.pop("ELECTRON_RUN_AS_NODE", None)
ENV.pop("ELECTRON_OZONE_PLATFORM_HINT", None)

extra_flags = ["--use-fake-device-for-media-stream"] if args.fake_camera else []
p = subprocess.Popen(
    [ELECTRON_BIN,
     ".", "--no-sandbox", "--ozone-platform=x11",
     "--user-data-dir=" + str(OUTDIR / "eprofile-cdp-real"), "--remote-debugging-port=9222"] + extra_flags,
    cwd=EAPP_DIR, stdout=open(str(OUTDIR / "e2e-cdp.log"), "w"),
    stderr=subprocess.STDOUT, env=ENV)
time.sleep(6)

def cdp_targets():
    with urllib.request.urlopen("http://127.0.0.1:9222/json/list", timeout=10) as r:
        return json.load(r)

t0 = time.time()
wsurl = None
while time.time() - t0 < 20 and not wsurl:
    try:
        for t in cdp_targets():
            if t.get("type") == "page" and "dist/index.html" in t.get("url", ""):
                wsurl = t["webSocketDebuggerUrl"]
    except Exception:
        time.sleep(0.5)
print("ws:", bool(wsurl))
if not wsurl:
    print("RESULT:", json.dumps({"error": "no CDP page target after 20s"}, indent=2))
    p.terminate()
    raise SystemExit(2)

import websocket
ws = websocket.create_connection(wsurl, timeout=30)
_mid = [0]
def ev(expr, await_promise=True):
    _mid[0] += 1
    ws.send(json.dumps({"id": _mid[0], "method": "Runtime.evaluate",
                        "params": {"expression": expr, "awaitPromise": await_promise,
                                   "returnByValue": True}}))
    while True:
        m = json.loads(ws.recv())
        if m.get("id") == _mid[0]:
            return m["result"]["result"].get("value")

def body_text():
    return ev("document.body.innerText") or ""

def click_btn(part):
    return ev(f"(() => {{ const b=[...document.querySelectorAll('button')].find(x=>x.textContent.includes('{part}')); if(!b) return 'missing'; b.click(); return 'clicked'; }})()")

out = {}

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

# (rss_kb, cpu_pct) per poll iteration, Verify click -> verdict.
res_samples = []

def finish(status):
    if res_samples:
        out["working_rss_mean_kb"] = round(sum(r for r, _ in res_samples) / len(res_samples))
        out["working_rss_max_kb"] = max(r for r, _ in res_samples)
        out["working_cpu_mean_pct"] = round(sum(c for _, c in res_samples) / len(res_samples), 2)
        out["working_cpu_max_pct"] = max(c for _, c in res_samples)
        out["working_samples"] = len(res_samples)
    out["status"] = status
    print("RESULT:", json.dumps(out, indent=2))
    try:
        ws.close()
    except Exception:
        pass
    p.terminate()
    try:
        p.wait(timeout=5)
    except Exception:
        p.kill()
    subprocess.run(["pkill", "-x", "electron"], capture_output=True)
    raise SystemExit(0 if status == "done" else 2)

ws_text0 = body_text()
print("start has Verify:", "Verify" in ws_text0)

# type via xdotool (proven), submit via Enter key is flaky-free too, but click Verify via CDP
import subprocess as sp
ids = sp.run(["xdotool", "search", "--onlyvisible", "--name", "Vite"], capture_output=True, text=True, env={**ENV, "DISPLAY": ":99"}).stdout.strip().split()
if not ids:
    out["error"] = "no Vite window found"
    finish("no-window")
W = ids[0]
sp.run(["xdotool", "windowfocus", "--sync", W], capture_output=True, env={**ENV, "DISPLAY": ":99"})
sp.run(["xdotool", "type", "TEST01"], capture_output=True, env={**ENV, "DISPLAY": ":99"})
t = time.time(); r = click_btn("Verify"); print("verify click:", r)
t_vclick = time.time()
while time.time() - t_vclick < 15:
    res_samples.append(sample_tree(p.pid)[:2])
    if "Capture Photo" in (body_text() or ""):
        break
    time.sleep(0.3)
out["enter_to_camera_s"] = round(time.time() - t_vclick, 2)
# camera step reached; wait for live frames (a real user waits for the
# viewfinder). Clicking Capture on a 0x0 video dead-ends silently (app bug:
# toBlob never fires, countdown expires) — see PERF_REPORT.
t_vid = time.time()
vw = 0
while time.time() - t_vid < 15:
    res_samples.append(sample_tree(p.pid)[:2])
    vw = ev("(()=>{const v=document.querySelector('video'); return v?v.videoWidth:0;})()") or 0
    if vw and vw > 0:
        break
    time.sleep(0.5)
print("videoWidth:", vw, "after", round(time.time() - t_vid, 2), "s")
t = time.time(); r = click_btn("Capture Photo"); print("capture click:", r)
t_cap = time.time()
preview_ok = False
while time.time() - t_cap < 60:
    res_samples.append(sample_tree(p.pid)[:2])
    bt = body_text() or ""
    if "Submit" in bt:
        preview_ok = True
        break
    if "Could not access camera" in bt or "Timeout" in bt or ("Enter your roll" in bt and "Capture Photo" not in bt):
        break
    time.sleep(0.5)
out["capture_click_s"] = round(time.time() - t_cap, 2)
print("camera body:", (body_text() or "")[:200].replace("\n", " | "))
if not preview_ok:
    # No preview (no camera, timeout, ...) — clicking Submit would be meaningless:
    # report skip instead of a ~40 s bogus timing like the pre-fix harness did.
    out["submit_to_result"] = "skipped (no preview)"
    out["result"] = None
    finish("no-preview")
# preview? click Submit
t = time.time(); r = click_btn("Submit"); print("submit click:", r)
t_sub = time.time()
res = None
while time.time() - t_sub < 40:
    res_samples.append(sample_tree(p.pid)[:2])
    bt = body_text() or ""
    for key in ["No face found", "Attendance marked", "Checkout successful", "Already", "No check-in", "Wait for", "Could not access"]:
        if key in bt:
            res = key
            break
    if res:
        break
    time.sleep(0.5)
out["submit_to_result_s"] = round(time.time() - t_sub, 2)
out["result"] = res
if res is None:
    out["warning"] = "result toast never appeared within 40 s"
finish("done")
