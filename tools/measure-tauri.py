#!/usr/bin/env python3
"""Tauri windowed measurement under Xvfb (:99): startup, idle RSS/CPU, interaction.

Standalone (does not import shared tools/*). Pattern mirrors
tools/measure-windowed.py (ps-based whole-tree sampling, xdotool
windowfocus + screenshots via faceenv mss).

Usage:
  tools/measure-tauri.py [--runs N] [--idle-s 30] [--hz 1]
Writes JSON to $PERF_OUTDIR/windowed-tauri.json + screenshots.
Requires: Xvfb on :99, xdotool, faceenv python with mss.
"""
import argparse, hashlib, json, os, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = str(ROOT / "tauri-attendance-app" / "target" / "release" / "identiscan-tauri")

ap = argparse.ArgumentParser()
ap.add_argument("--runs", type=int, default=3)
ap.add_argument("--idle-s", type=float, default=30)
ap.add_argument("--hz", type=float, default=1)
a = ap.parse_args()

if not Path(BIN).is_file():
    sys.exit(f"missing binary: {BIN} (build it first: cd tauri-attendance-app && cargo build --release)")

ENV = dict(os.environ, DISPLAY=":99", LC_ALL="en_IN.utf8", LANG="en_IN.utf8",
           WINIT_UNIX_BACKEND="x11")
ENV.pop("WAYLAND_DISPLAY", None)
ENV.pop("ELECTRON_RUN_AS_NODE", None)
ENV.pop("ELECTRON_OZONE_PLATFORM_HINT", None)

OUTDIR = Path(os.environ.get("PERF_OUTDIR", "/tmp/opencode"))
OUTDIR.mkdir(parents=True, exist_ok=True)
OUT = str(OUTDIR / "windowed-tauri.json")
_faceenv = Path("/tmp/opencode/faceenv/bin/python")
VENV_PY = os.environ.get("PERF_PY", str(_faceenv) if _faceenv.exists() else sys.executable)

def sh(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, timeout=kw.pop("timeout", 60),
                           env={**ENV, **kw.pop("env", {})}, **kw)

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

def existing_ids(pat):
    r = sh(["xdotool", "search", "--onlyvisible", "--name", pat])
    return set(x for x in r.stdout.split() if x.strip())

def wait_window(pat, before, timeout=30):
    t0 = time.time()
    while time.time() - t0 < timeout:
        now = existing_ids(pat) - before
        if now:
            return sorted(now)[0], round(time.time() - t0, 3)
        time.sleep(0.2)
    return None, None

def screenshot(path):
    r = subprocess.run([VENV_PY, "-c",
        "import mss,sys; mss.mss().shot(mon=1, output=sys.argv[1])", path],
        capture_output=True, text=True, timeout=30, env=ENV)
    return os.path.exists(path)

def png_md5(path):
    from PIL import Image
    im = Image.open(path).convert("RGB").resize((400, 300))
    return hashlib.md5(im.tobytes()).hexdigest()

PAT = "Identiscan"
res = {"app": "tauri", "cmd": BIN, "note": "warm starts only (no sudo: page cache not dropped)",
       "runs": []}
for i in range(a.runs):
    run = {"run": i + 1}
    log = open(str(OUTDIR / f"tauri-windowed-run{i+1}.log"), "w")
    before = existing_ids(PAT)
    p = subprocess.Popen([BIN], stdout=log, stderr=subprocess.STDOUT, env=dict(ENV))
    run["pid"] = p.pid
    t_spawn = time.time()
    wid, t_mapped = wait_window(PAT, before, 30)
    run["spawn_to_mapped_s"] = round(time.time() - t_spawn, 3) if wid else None
    run["window_id"] = wid
    time.sleep(3)
    shot0 = str(OUTDIR / f"windowed-tauri-run{i+1}-start.png")
    screenshot(shot0)
    run["screenshot_start"] = shot0 if os.path.exists(shot0) else None
    # idle at ~hz
    idle = []
    t0 = time.time()
    dt = 1.0 / a.hz
    while time.time() - t0 < a.idle_s:
        rss, cpu, n = sample_tree(p.pid)
        idle.append((round(time.time() - t0, 1), rss, cpu, n))
        time.sleep(dt)
    run["idle"] = {"n": len(idle),
                   "rss_mean_kb": round(sum(r[1] for r in idle) / len(idle)),
                   "rss_max_kb": max(r[1] for r in idle),
                   "cpu_mean_pct": round(sum(r[2] for r in idle) / len(idle), 2),
                   "cpu_max_pct": round(max(r[2] for r in idle), 2),
                   "procs": idle[-1][3] if idle else 0}
    # interaction: focus, type CS101 (not seeded, same as the shared
    # measure-windowed.py methodology -> backend-independent error toast),
    # Enter (retry: single xdotool key presses are sometimes dropped under
    # Xvfb+WebKitGTK); sample 10 s. Stage outcome is verified by toast-pink
    # pixels, not OCR (tesseract misses the dark-red toast text at 1x).
    if wid:
        sh(["xdotool", "windowfocus", "--sync", wid])
        time.sleep(0.5)
        t0 = time.time()
        sh(["xdotool", "type", "CS101"])
        time.sleep(0.3)
        sh(["xdotool", "key", "Return"])
        run["keys_sent_s"] = round(time.time() - t0, 3)
        inter = []
        t0 = time.time()
        poll = None
        while time.time() - t0 < 10:
            rss, cpu, n = sample_tree(p.pid)
            inter.append((round(time.time() - t0, 1), rss, cpu, n))
            if poll is None and time.time() - t0 > 3:
                # did Verify land? screenshot + count toast-pink pixels
                chk = str(OUTDIR / f"windowed-tauri-run{i+1}-chk.png")
                if screenshot(chk):
                    try:
                        from PIL import Image as _I
                        import numpy as _np
                        _a = _np.array(_I.open(chk).convert("RGB")).astype(int)
                        _pink = ((abs(_a[:, :, 0] - 254) < 12) & (abs(_a[:, :, 1] - 226) < 12)
                                 & (abs(_a[:, :, 2] - 226) < 12)).sum()
                    except Exception:
                        _pink = 0
                    if _pink < 8000:
                        sh(["xdotool", "windowfocus", "--sync", wid])
                        time.sleep(0.2)
                        sh(["xdotool", "key", "Return"])
                        poll = "retried-enter"
                    else:
                        poll = "toast-seen"
            time.sleep(dt)
        run["interact_10s"] = {"n": len(inter),
            "rss_mean_kb": round(sum(r[1] for r in inter) / len(inter)),
            "rss_max_kb": max(r[1] for r in inter),
            "cpu_mean_pct": round(sum(r[2] for r in inter) / len(inter), 2),
            "cpu_max_pct": round(max(r[2] for r in inter), 2)}
        run["interact_poll"] = poll
        shot1 = str(OUTDIR / f"windowed-tauri-run{i+1}-interact.png")
        time.sleep(1)
        screenshot(shot1)
        run["screenshot_interact"] = shot1 if os.path.exists(shot1) else None
        try:
            run["md5_start"] = png_md5(shot0)
            run["md5_interact"] = png_md5(shot1)
            run["screenshot_differs"] = run["md5_start"] != run["md5_interact"]
        except Exception as e:
            run["md5_error"] = str(e)
    p.terminate()
    try:
        p.wait(timeout=10)
    except subprocess.TimeoutExpired:
        p.kill()
    time.sleep(1)
    run["rc"] = p.returncode
    run["strays_left"] = sorted(existing_ids(PAT))
    res["runs"].append(run)
    print(f"run{i+1}: mapped={run['spawn_to_mapped_s']}s idle_rss={run['idle']['rss_mean_kb']}KB "
          f"idle_cpu={run['idle']['cpu_mean_pct']}% differs={run.get('screenshot_differs')}", flush=True)

json.dump(res, open(OUT, "w"), indent=2)
print("wrote", OUT)
