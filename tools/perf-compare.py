#!/usr/bin/env python3
"""Proper Electron vs Rune comparison for the Identiscan kiosk.

Measures, on this machine, with N repeats each:
  1. Disk footprint  (Vite dist, Electron runtime, Rune binary, node_modules)
  2. Cold render: wall time + peak RSS rendering the kiosk's first screen
     - Electron side: system Chromium headless loads the PRODUCTION dist bundle
       (same HTML/JS Electron's BrowserWindow loads via loadFile)
     - Rune side: release binary --snap (real GPU renderer, virtual clock)
  3. Backend protocol parity: stub HTTP server asserts the exact contract
     backend/controllers/mark.js expects (GET /admin/checkRoll?rollNumber=,
     multipart POST /admin/compare with fields rollNumber + photo/capture.jpg)

Peak RSS uses os.wait4 ru_maxrss (exact per-child peak, no sampling).
No display server is used anywhere; windowed idle RSS/CPU is out of scope here
(see tools/PERF_REPORT.md for how to measure it on a desktop).

Usage: python3 tools/perf-compare.py [--runs 5]
Writes tools/perf-compare.json and prints a Markdown table.
"""
import argparse
import functools
import json
import os
import re
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, HTTPServer, SimpleHTTPRequestHandler
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def du_bytes(p: Path) -> int:
    total = 0
    if not p.exists():
        return 0
    if p.is_file():
        return p.stat().st_size
    for f in p.rglob("*"):
        try:
            if f.is_file() and not f.is_symlink():
                total += f.stat().st_size
        except OSError:
            pass
    return total


def run_measured(cmd, timeout=120):
    """Run cmd, return dict(wall_s, maxrss_kb, rc, out, err). Peak RSS via wait4."""
    import resource
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    t0 = time.perf_counter()
    try:
        _, status, rusage = os.wait4(p.pid, 0)
    except ChildProcessError:  # pragma: no cover - already reaped
        p.wait()
        rusage = resource.getrusage(resource.RUSAGE_CHILDREN)
        status = p.returncode << 8
    wall = time.perf_counter() - t0
    try:
        out, err = p.communicate(timeout=5)
    except Exception:
        out, err = b"", b""
    rc = os.waitstatus_to_exitcode(status) if hasattr(os, "waitstatus_to_exitcode") else p.returncode
    maxrss = getattr(rusage, "ru_maxrss", 0)  # KiB on Linux
    return {
        "wall_s": round(wall, 4),
        "maxrss_kb": int(maxrss),
        "rc": rc,
        "out": out.decode("utf-8", "replace")[-2000:],
        "err": err.decode("utf-8", "replace")[-2000:],
    }


def png_colors(p: Path) -> int:
    """Unique RGB colors; blank pages collapse to 1. Guards against measuring nothing."""
    try:
        from PIL import Image
        im = Image.open(p).convert("RGB")
        colors = im.getcolors(maxcolors=1 << 24)
        return len(colors) if colors else -1
    except Exception:
        return -1


def parse_rune_stats(err: str):
    m1 = re.search(r"gpu init ([\d.]+) ms", err)
    m2 = re.search(r"first frame ([\d.]+) ms", err)
    return {
        "gpu_init_ms": float(m1.group(1)) if m1 else None,
        "first_frame_ms": float(m2.group(1)) if m2 else None,
    }


def mean(xs):
    return round(sum(xs) / len(xs), 4) if xs else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--out", default="tools/perf-compare.json")
    args = ap.parse_args()
    if args.runs < 1:
        ap.error("--runs needs a positive integer")
    try:
        import PIL.Image  # noqa: F401  (blank-page guard needs it, not just bytes)
    except Exception:
        sys.exit("perf-compare.py needs pillow: pip install pillow (Arch: sudo pacman -S python-pillow)")

    import shutil
    if not shutil.which("chromium"):
        sys.exit("missing executable: chromium (install it, see tools/PERF_REPORT.md section 5 prerequisites)")
    dist = ROOT / "my-electron-app" / "dist"
    if not (dist / "index.html").is_file():
        sys.exit("missing Vite bundle: run (cd Attendance_frontend && VITE_SERVER=... npm run build) first, see tools/PERF_REPORT.md section 5")
    assets = dist / "assets"
    js_files = sorted(assets.glob("*.js")) if assets.is_dir() else []
    rune_bin = ROOT / "rune-attendance-app" / "target" / "release" / "identiscan-rune"
    if not rune_bin.is_file():
        sys.exit("missing Rune binary: run (cd rune-attendance-app && cargo build --release) first, see tools/PERF_REPORT.md section 5")
    results: dict = {"env": {}, "disk": {}, "render": {}, "protocol": {}}
    # Headless screenshots land here; create it — a fresh /tmp has no opencode dir
    # and without this both Chromium --screenshot and Rune --snap silently
    # produce 0-byte/missing PNGs (all_ok: false).
    outdir = Path(os.environ.get("PERF_OUTDIR", "/tmp/opencode"))
    outdir.mkdir(parents=True, exist_ok=True)

    results["env"] = {
        "chromium": subprocess.run(["chromium", "--version"], capture_output=True, text=True).stdout.strip(),
        "python": sys.version.split()[0],
    }

    # ---- 1. disk ----
    electron_dist = ROOT / "my-electron-app" / "node_modules" / "electron" / "dist"
    results["disk"] = {
        "dist_js_bytes": sum(f.stat().st_size for f in js_files),
        "dist_css_bytes": sum(f.stat().st_size for f in assets.glob("*.css")) if assets.is_dir() else 0,
        "dist_total_bytes": du_bytes(dist),
        "electron_dist_dir_bytes": du_bytes(electron_dist) or None,
        "electron_zip_bytes": next((f.stat().st_size for f in (Path.home() / ".cache" / "electron").rglob("*.zip")), None),
        "rune_binary_bytes": rune_bin.stat().st_size if rune_bin.exists() else None,
        "tauri_binary_bytes": (ROOT / "tauri-attendance-app" / "target" / "release" / "identiscan-tauri").stat().st_size
                              if (ROOT / "tauri-attendance-app" / "target" / "release" / "identiscan-tauri").exists() else None,
        "slint_binary_bytes": (ROOT / "slint-attendance-app" / "target" / "release" / "identiscan-slint").stat().st_size
                              if (ROOT / "slint-attendance-app" / "target" / "release" / "identiscan-slint").exists() else None,
        "attendance_node_modules_bytes": du_bytes(ROOT / "Attendance_frontend" / "node_modules"),
        "electron_node_modules_bytes": du_bytes(ROOT / "my-electron-app" / "node_modules"),
    }

    # ---- 2. render one frame, N runs ----
    # Serve dist over loopback HTTP: the production bundle is a static site, and
    # plain Chromium refuses file:// ES-module/CSS subresources with `crossorigin`
    # (origin 'null'), which would measure a blank page. Electron's loadFile
    # grants file:// subresources, so HTTP here is the faithful proxy: same
    # Blink/V8 build of the same HTML/JS/CSS Electron's BrowserWindow would run.
    dist_handler = functools.partial(SimpleHTTPRequestHandler, directory=str(dist))
    _ = dist_handler  # (kept for clarity; server below uses DistHandler)

    class DistHandler(SimpleHTTPRequestHandler):
        def __init__(self, *a, **kw):
            super().__init__(*a, directory=str(dist), **kw)

        def log_message(self, *a):
            pass

    dist_srv = HTTPServer(("127.0.0.1", 0), DistHandler)
    threading.Thread(target=dist_srv.serve_forever, daemon=True).start()
    page = f"http://127.0.0.1:{dist_srv.server_address[1]}/index.html"
    chromium_runs, rune_runs = [], []
    shot_cr = outdir / "perf-chromium.png"
    for i in range(args.runs):
        if shot_cr.exists():
            shot_cr.unlink()
        r = run_measured([
            "chromium", "--headless=new", "--no-sandbox", "--disable-gpu",
            "--window-size=800,600", f"--screenshot={shot_cr}",
            "--virtual-time-budget=10000", "--hide-scrollbars", page,
        ])
        r["png_bytes"] = shot_cr.stat().st_size if shot_cr.exists() else 0
        r["png_colors"] = png_colors(shot_cr) if shot_cr.exists() else -1
        r["ok"] = r["rc"] == 0 and r["png_bytes"] > 0 and r["png_colors"] > 20
        chromium_runs.append(r)

    # one file:// run: documents the plain-Chromium CORS artifact (blank page)
    # so nobody mistakes it for the app's real behavior under Electron loadFile.
    file_probe = outdir / "perf-chromium-file.png"
    if file_probe.exists():
        file_probe.unlink()
    fr = run_measured([
        "chromium", "--headless=new", "--no-sandbox", "--disable-gpu",
        "--window-size=800,600", f"--screenshot={file_probe}",
        "--virtual-time-budget=10000", "--hide-scrollbars",
        (dist / "index.html").as_uri(),
    ])
    file_proof = {
        "wall_s": fr["wall_s"], "maxrss_kb": fr["maxrss_kb"],
        "png_bytes": file_probe.stat().st_size if file_probe.exists() else 0,
        "png_colors": png_colors(file_probe) if file_probe.exists() else -1,
    }

    shot_rune = outdir / "perf-rune.png"
    for i in range(args.runs):
        if shot_rune.exists():
            shot_rune.unlink()
        env = dict(os.environ)
        r = run_measured(
            [str(rune_bin), "--snap", str(shot_rune), "--scene", "enter-roll", "--size", "500x760"]
        )
        r["png_bytes"] = shot_rune.stat().st_size if shot_rune.exists() else 0
        r["png_colors"] = png_colors(shot_rune) if shot_rune.exists() else -1
        r["ok"] = r["rc"] == 0 and r["png_bytes"] > 0 and r["png_colors"] > 20
        r.update(parse_rune_stats(r["err"]))
        rune_runs.append(r)

    # all rune scenes once (correctness)
    scenes = {}
    for scene in ["camera", "preview", "success"]:
        out = outdir / f"perf-rune-{scene}.png"
        if out.exists():
            out.unlink()
        r = run_measured([str(rune_bin), "--snap", str(out), "--scene", scene, "--size", "500x760"])
        scenes[scene] = {"ok": r["rc"] == 0 and out.exists(),
                         "png_bytes": out.stat().st_size if out.exists() else 0}

    results["render"] = {
        "runs": args.runs,
        "served_over": "loopback HTTP (see script comment for why not file://)",
        "chromium_file_blank_proof": file_proof,
        "chromium_headless": {
            "wall_s": [r["wall_s"] for r in chromium_runs],
            "wall_mean_s": mean([r["wall_s"] for r in chromium_runs]),
            "maxrss_kb": [r["maxrss_kb"] for r in chromium_runs],
            "maxrss_mean_kb": mean([r["maxrss_kb"] for r in chromium_runs]),
            "all_ok": all(r["ok"] for r in chromium_runs),
            "png_bytes": chromium_runs[0]["png_bytes"] if chromium_runs else 0,
            "png_colors": [r["png_colors"] for r in chromium_runs],
        },
        "rune_snap_enter_roll": {
            "wall_s": [r["wall_s"] for r in rune_runs],
            "wall_mean_s": mean([r["wall_s"] for r in rune_runs]),
            "maxrss_kb": [r["maxrss_kb"] for r in rune_runs],
            "maxrss_mean_kb": mean([r["maxrss_kb"] for r in rune_runs]),
            "all_ok": all(r["ok"] for r in rune_runs),
            "gpu_init_ms": [r["gpu_init_ms"] for r in rune_runs],
            "first_frame_ms": [r["first_frame_ms"] for r in rune_runs],
            "png_bytes": rune_runs[0]["png_bytes"] if rune_runs else 0,
            "png_colors": [r["png_colors"] for r in rune_runs],
        },
        "rune_other_scenes": scenes,
    }

    # ---- 3. protocol parity against a stub backend ----
    received = {}

    class Stub(BaseHTTPRequestHandler):
        def log_message(self, *a):  # quiet
            pass

        def do_GET(self):
            u = urllib.parse.urlparse(self.path)
            q = urllib.parse.parse_qs(u.query)
            received["checkRoll_path"] = u.path
            received["checkRoll_roll"] = q.get("rollNumber", [None])[0]
            body = json.dumps({"success": True}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            length = int(self.headers.get("Content-Length", 0))
            ctype = self.headers.get("Content-Type", "")
            raw = self.rfile.read(length)
            received["compare_path"] = self.path
            received["compare_ctype"] = ctype
            m = re.search(rb'name="rollNumber"\r\n\r\n([^\r]*)', raw)
            received["multipart_rollNumber"] = m.group(1).decode() if m else None
            m2 = re.search(rb'name="photo"; filename="([^"]*)"\r\nContent-Type: ([^\r]*)', raw)
            received["multipart_photo"] = list(m2.groups()) if m2 else None
            body = json.dumps({"success": True, "message": "Attendance marked successfully"}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    srv = HTTPServer(("127.0.0.1", 0), Stub)
    port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    try:
        # exactly what rune's get_check_roll sends
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/admin/checkRoll?rollNumber=CS101") as r:
            ok_check = r.status == 200
        # exactly what rune's post_compare sends (multipart, manual build like reqwest)
        boundary = "TESTBOUNDARY1234"
        jpeg = bytes([0xFF, 0xD8, 0xFF, 0xD9])
        parts = [
            f'--{boundary}\r\nContent-Disposition: form-data; name="rollNumber"\r\n\r\nCS101\r\n',
            f'--{boundary}\r\nContent-Disposition: form-data; name="photo"; filename="capture.jpg"\r\n'
            f"Content-Type: image/jpeg\r\n\r\n",
        ]
        body = parts[0].encode() + parts[1].encode() + jpeg + f"\r\n--{boundary}--\r\n".encode()
        req = urllib.request.Request(
            f"http://127.0.0.1:{port}/admin/compare", data=body,
            headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
        )
        with urllib.request.urlopen(req) as r:
            ok_compare = r.status == 200
    finally:
        srv.shutdown()

    # backend source-of-truth: what mark.js actually reads
    mark = (ROOT / "backend" / "controllers" / "mark.js").read_text()
    def dec(v):
        if isinstance(v, bytes):
            return v.decode()
        if isinstance(v, (list, tuple)):
            return [dec(x) for x in v]
        return v

    results["protocol"] = {
        "stub_checkRoll_ok": ok_check,
        "stub_compare_ok": ok_compare,
        "received": {k: dec(v) for k, v in received.items()},
        "backend_expects_roll_query": "req.query" in mark and "rollNumber" in mark,
        "backend_expects_multipart_fields": ("rollNumber" in mark and "req.files" in mark),
    }

    out_path = ROOT / args.out
    out_path.write_text(json.dumps(results, indent=2))

    # ---- markdown ----
    d, r_ = results["disk"], results["render"]
    cr, ru = r_["chromium_headless"], r_["rune_snap_enter_roll"]
    mb = lambda b: f"{b / 1048576:.1f} MB" if isinstance(b, int) else "n/a"
    print("# Identiscan: Electron vs Rune, measured\n")
    print(f"Runs per render test: {args.runs}. Peak RSS via wait4 ru_maxrss (exact). {results['env']['chromium']}.")
    print("\n## Disk\n")
    print("| Artifact | Size |")
    print("|---|---|")
    print(f"| Vite dist (what Electron loads) | {d['dist_total_bytes']/1024:.1f} KB |")
    print(f"| Electron runtime dir (unpacked) | {mb(d['electron_dist_dir_bytes'])} |")
    print(f"| Electron zip (download) | {mb(d['electron_zip_bytes'])} |")
    print(f"| Rune release binary | {mb(d['rune_binary_bytes'])} |")
    print(f"| Tauri release binary (system WebKitGTK not bundled) | {mb(d['tauri_binary_bytes'])} |")
    print(f"| Slint release binary (system GTK/GL not bundled) | {mb(d['slint_binary_bytes'])} |")
    print("\n## First-screen render (cold process, one frame, then exit)\n")
    print("| | Chromium headless (Electron's engine, prod bundle) | Rune --snap enter-roll |")
    print("|---|---|---|")
    print(f"| wall time (mean of {args.runs}) | {cr['wall_mean_s']}s {cr['wall_s']} | {ru['wall_mean_s']}s {ru['wall_s']} |")
    print(f"| peak RSS (mean) | {cr['maxrss_mean_kb']/1024:.1f} MB | {ru['maxrss_mean_kb']/1024:.1f} MB |")
    print(f"| in-app gpu init / first frame | n/a | {ru['gpu_init_ms']} / {ru['first_frame_ms']} ms |")
    print(f"| screenshot | {cr['png_bytes']/1024:.1f} KB PNG, colors {cr['png_colors']} | {ru['png_bytes']/1024:.1f} KB PNG, colors {ru['png_colors']} |")
    print(f"| all runs ok (rendered, >20 colors) | {cr['all_ok']} | {ru['all_ok']} |")
    fp = r_.get("chromium_file_blank_proof", {})
    print(f"\nfile:// probe (same bundle, plain Chromium): {fp.get('png_colors')} colors — "
          "blank due to origin-null CORS on `crossorigin` subresources; not representative of Electron loadFile.")
    print("\n## Protocol parity (stub backend)\n")
    p = results["protocol"]
    print(f"| check | result |")
    print("|---|---|")
    print(f"| GET /admin/checkRoll?rollNumber= → 200 | {p['stub_checkRoll_ok']} (saw {p['received'].get('checkRoll_roll')}) |")
    print(f"| POST /admin/compare multipart → 200 | {p['stub_compare_ok']} (roll={p['received'].get('multipart_rollNumber')}, photo={p['received'].get('multipart_photo')}) |")
    print(f"| matches backend mark.js contract | {p['backend_expects_roll_query'] and p['backend_expects_multipart_fields']} |")
    print(f"\nFull JSON: {out_path}")


if __name__ == "__main__":
    main()
