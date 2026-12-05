#!/usr/bin/env python3
"""Windowed measurement under Xvfb (:99): startup, idle RSS/CPU, interaction.

Usage:
  measure-windowed.py electron   # electron needs the instrumented copy, see EAPP_DIR below
  measure-windowed.py rune       # release identiscan-rune
  measure-windowed.py slint      # release identiscan-slint
Writes JSON to $PERF_OUTDIR/windowed-<app>.json + screenshots.
Requires: Xvfb on :99, xdotool, venv python with mss (for screenshots).
"""
import json, os, re, subprocess, sys, time
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
RUNE_BIN = str(ROOT / "rune-attendance-app" / "target" / "release" / "identiscan-rune")
SLINT_BIN = str(ROOT / "slint-attendance-app" / "target" / "release" / "identiscan-slint")
ELECTRON_BIN = str(ROOT / "my-electron-app" / "node_modules" / "electron" / "dist" / "electron")
EAPP_DIR = os.environ.get("EAPP_DIR", "/tmp/opencode/eapp")  # instrumented copy, see tools/PERF_REPORT.md section 5

if len(sys.argv) != 2 or sys.argv[1] not in ("electron", "rune", "slint"):
    sys.exit("usage: measure-windowed.py electron|rune|slint")
APP = sys.argv[1]
BIN = {"electron": ELECTRON_BIN, "rune": RUNE_BIN, "slint": SLINT_BIN}[APP]
if APP == "electron" and not Path(EAPP_DIR, "main.js").is_file():
    sys.exit(f"instrumented Electron copy missing at {EAPP_DIR}: build it first, see tools/PERF_REPORT.md section 5 (cp tools/eapp-perf-main.js ...)")
import shutil
def need_exe(path, hint):
    if not (Path(path).is_file() if "/" in path else shutil.which(path)):
        sys.exit(f"missing executable: {path} ({hint})")
need_exe(BIN, "build it first, see tools/PERF_REPORT.md section 5")
ENV = dict(os.environ, DISPLAY=":99", LC_ALL="en_IN.utf8", LANG="en_IN.utf8")
ENV.pop("ELECTRON_RUN_AS_NODE", None)
ENV.pop("ELECTRON_OZONE_PLATFORM_HINT", None)
OUTDIR = Path(os.environ.get("PERF_OUTDIR", "/tmp/opencode"))
OUTDIR.mkdir(parents=True, exist_ok=True)
OUT = str(OUTDIR / f"windowed-{APP}.json")
_faceenv = Path("/tmp/opencode/faceenv/bin/python")
VENV_PY = os.environ.get("PERF_PY", str(_faceenv) if _faceenv.exists() else sys.executable)
try:
    subprocess.run([VENV_PY, "-c", "import mss"], capture_output=True, check=True, timeout=60)
except Exception:
    sys.exit(f"windowed screenshots need mss in the screenshot python ({VENV_PY}): "
             "pip install mss, or set PERF_PY to a python that has it")

def sh(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, timeout=kw.pop("timeout", 60), env={**ENV, **kw.pop("env", {})}, **kw)

def sample_tree(root):
    try:
        ps = subprocess.run(["ps", "-e", "-o", "pid=,ppid=,rss=,pcpu="], capture_output=True, text=True, check=True).stdout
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

def existing_ids(name_pat):
    r = sh(["xdotool", "search", "--onlyvisible", "--name", name_pat])
    return set(x for x in r.stdout.split() if x.strip())

def wait_window(name_pat, before, timeout=30):
    t0 = time.time()
    while time.time() - t0 < timeout:
        now = existing_ids(name_pat) - before
        if now:
            return sorted(now)[0], round(time.time() - t0, 3)
        time.sleep(0.2)
    return None, None

def screenshot(path):
    r = subprocess.run([VENV_PY, "-c",
        "import mss,sys; mss.mss().shot(mon=1, output=sys.argv[1])", path],
        capture_output=True, text=True, timeout=30, env=ENV)
    return os.path.exists(path)

res = {"app": APP, "phases": {}}
pat = "Vite" if APP == "electron" else "Identiscan"
# start clean: no strays from earlier runs, snapshot pre-existing windows
sh(["pkill", "-f", "[e]lectron/dist/[e]lectron"]) if APP == "electron" else None
sh(["pkill", "-f", "[i]dentiscan-rune"]) if APP == "rune" else None
sh(["pkill", "-f", "[i]dentiscan-slint"]) if APP == "slint" else None
time.sleep(1)
before = existing_ids(pat)
if APP == "electron":
    profile = os.environ.get("EPROFILE", str(OUTDIR / "eprofile-warm"))
    log = open(str(OUTDIR / "electron-windowed-full.log"), "w")
    p = subprocess.Popen(
        [ELECTRON_BIN,
         ".", "--no-sandbox", "--ozone-platform=x11", f"--user-data-dir={profile}"],
        cwd=EAPP_DIR, stdout=log, stderr=subprocess.STDOUT,
        env={k: v for k, v in ENV.items() if k != "ELECTRON_RUN_AS_NODE"})
    res["cmd"] = "electron . (instrumented copy)"
else:
    log = open(str(OUTDIR / f"{APP}-windowed-full.log"), "w")
    renv = dict(ENV, WINIT_UNIX_BACKEND="x11", WAYLAND_DISPLAY="")
    p = subprocess.Popen(
        [BIN],
        stdout=log, stderr=subprocess.STDOUT, env=renv)
    res["cmd"] = BIN

t_spawn = time.time()
# NOTE: the HTML <title> ("Vite + React") replaces the BrowserWindow title once loaded.
wid, t_mapped = wait_window(pat, before, 30)
res["spawn_to_mapped_s"] = round(time.time() - t_spawn, 3) if wid else None
res["window_id"] = wid
time.sleep(3)  # let first paint settle
shot0 = str(OUTDIR / f"windowed-{APP}-start.png")
screenshot(shot0)
res["screenshot_start"] = shot0 if os.path.exists(shot0) else None

# idle 30 s at 10 Hz
idle = []
t0 = time.time()
while time.time() - t0 < 30:
    rss, cpu, n = sample_tree(p.pid)
    idle.append((round(time.time() - t0, 1), rss, cpu, n))
    time.sleep(0.1)
res["phases"]["idle_30s"] = {"samples": idle, "rss_mean_kb": sum(r[1] for r in idle) / len(idle),
                             "cpu_mean_pct": sum(r[2] for r in idle) / len(idle),
                             "rss_max_kb": max(r[1] for r in idle)}

# interaction: type roll + Enter (Verify w/o backend -> error toast, still exercises UI)
if wid:
    # windowfocus (XSetInputFocus) works without a WM; windowactivate (EWMH)
    # needs one and silently does nothing on bare Xvfb.
    sh(["xdotool", "windowfocus", "--sync", wid])
    time.sleep(0.5)
    t0 = time.time()
    sh(["xdotool", "type", "CS101"])
    time.sleep(0.3)
    sh(["xdotool", "key", "Return"])
    res["interaction_keys_sent_s"] = round(time.time() - t0, 3)
    inter = []
    t0 = time.time()
    while time.time() - t0 < 10:
        rss, cpu, n = sample_tree(p.pid)
        inter.append((round(time.time() - t0, 1), rss, cpu, n))
        time.sleep(0.1)
    res["phases"]["interact_10s"] = {"samples": inter, "rss_mean_kb": sum(r[1] for r in inter) / len(inter),
                                     "cpu_mean_pct": sum(r[2] for r in inter) / len(inter),
                                     "rss_max_kb": max(r[1] for r in inter)}
    shot1 = str(OUTDIR / f"windowed-{APP}-interact.png")
    screenshot(shot1)
    res["screenshot_interact"] = shot1 if os.path.exists(shot1) else None

p.terminate()
try:
    p.wait(timeout=10)
except subprocess.TimeoutExpired:
    p.kill()
# belt and suspenders: make sure the whole tree is gone
if APP == "electron":
    sh(["pkill", "-f", "[e]lectron/dist/[e]lectron"])
elif APP == "rune":
    sh(["pkill", "-f", "[i]dentiscan-rune"])
else:
    sh(["pkill", "-f", "[i]dentiscan-slint"])
time.sleep(1)
res["rc"] = p.returncode
res["strays_left"] = sorted(existing_ids(pat))
json.dump(res, open(OUT, "w"), indent=2)
print(json.dumps({k: v for k, v in res.items() if k != "phases"}, indent=2))
print("idle_rss_mean_kb:", res["phases"]["idle_30s"]["rss_mean_kb"],
      "idle_cpu_mean:", round(res["phases"]["idle_30s"]["cpu_mean_pct"], 2))
