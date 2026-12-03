# Identiscan kiosk: Electron vs Rune — full measurement report

Date: 2026-12-03. Machine: CachyOS Linux, x86_64, 12 cores, 15 GB RAM, NVMe.
Display: Xvfb `:99` (1280×800) + Mesa lavapipe (software Vulkan/GL).
Machine-readable: `tools/perf-compare.json` (headless), `tools/perf-windowed.json`
(windowed + E2E + server). Harness: `tools/perf-test.sh`,
`tools/perf-compare.py`, `tools/measure-windowed.py`, `tools/e2e-clients.py`,
`tools/e2e-electron-cdp.py`. Reproduce: `bash tools/perf-test.sh` (headless)
and §5 (windowed/full-stack).

Electron is already at its latest release (npm `electron@45.6.0` = repo pin —
nothing to upgrade). System Chromium 157 stands in for Electron 45's bundled
Chromium 156 for the *renderer-only* headless test; every windowed test runs
the **real Electron binary** with the **real camera** (`/dev/video0`, 1080p).

## 1. Results

### Disk footprint

| Artifact | Size |
|---|---|
| Vite `dist/` (the app both sides load) | 279 KB (JS 275 KB + CSS 2.2 KB) |
| Electron 45 runtime, unpacked dir | **274 MB** |
| Electron 45 runtime, download zip | 118 MB |
| Electron single binary | 224 MB |
| Rune release binary | **56 MB** (44 MB stripped) — ~5× smaller |

### Startup: process spawn → visible window

| | Electron | Rune |
|---|---|---|
| Cold (drop_caches + fresh profile, N=3) | **625 / 842 / 624 ms** to `window-shown` | **309 / 313 / 326 ms** to mapped |
| Warm | 0.65 s mapped; in-app `ready-to-show` 152–444 ms | 0.23–0.24 s mapped |
| In-app markers (Electron) | `app-ready` 34–159 ms after `main.js` loads — i.e. markers miss ~400 ms of binary/V8/Chromium init; spawn-relative numbers are the honest ones | headless: GPU init ~59 ms, first frame ~24 ms |

Rune's cold runs are strikingly consistent (no JIT warmup curve to climb).

### Windowed idle, 30 s at 10 Hz (whole PID tree)

| | Electron (6 procs) | Rune (1 proc) |
|---|---|---|
| RSS mean / max | **607 / 610 MB** | **152 / 153 MB**, flat |
| CPU mean | 5.3 % (SwiftShader compositing under Xvfb) | 1.7 % |

### Interaction: type roll + Enter, 10 s sampling

| | Electron | Rune |
|---|---|---|
| RSS mean / max | 617 / 618 MB | 161 / 161 MB |
| CPU mean | 1.6 % | 0.8 % |

### Headless one-frame render (no display at all)

| | Chromium 157 headless, prod bundle | Rune `--snap` |
|---|---|---|
| Wall (mean of 5) | 1.25 s | 0.06–0.16 s |
| Peak RSS | 240 MB, rock-steady | 51–122 MB across sessions (see §6), ~60 MB typical |

### Server side (real stack: memory-Mongo + node API + real dlib Flask)

| Op | Latency |
|---|---|
| `GET checkRoll` | 21 ms cold → 5–7 ms warm |
| `POST compare`, live 720p frame, **no face** → 400 | 1.07–1.17 s |
| Flask `compare`, portrait vs itself → 200, `dist 0.0` | 1.48–1.63 s |
| dlib HOG detect, empty 720p room | 294 ms, 0 faces |
| dlib HOG detect + encode, enrolled portrait | 727 + 121 ms, 1 face |
| Camera first grab (opencv, 720p) | 1.34 s (incl. auto-exposure settle) |

### Client-perceived E2E (real apps, real backend, real camera, real dlib)

| Step | Electron (CDP clicks) | Rune (xdotool) |
|---|---|---|
| Enter → camera step (checkRoll round trip) | 0.3 s | 0.08 s |
| Capture click → preview | **0.5 s** (canvas drawImage + toBlob, 1080p) | **~1.1 s** (V4L2 open + 350 ms settle + 1080p grab + JPEG + UI; nokhwa standalone ≈ 1.05 s/grab) |
| Submit → result toast | 2.0–3.5 s, “No face found” | ~2.2 s, “No face found in the first image.” |
| Preview pixels | 1920×1080 live frame | `1920x1080 · 57 KB` |

Both E2E verdicts are negative because the room is empty; the positive dlib
path (1.5 s) was measured directly against Flask. E2E submit times carry poll
granularity (0.3–0.5 s) plus first-run V8 warmup on the Electron side (3.5 s on
a cold renderer vs 2.0 s warmed); the server-side curl rows above are the
precise backend anchor (~1.1 s), identical for both clients.

## 2. Why Rune is faster here (not just “Rust vs JS”)

1. **No browser engine boot.** Chromium init (binary page-in, V8, Blink, fonts,
   276 KB JS parse/compile + React boot) costs ~0.5–1 s before first paint.
   Rune links one binary and renders in ~24 ms.
2. **No DOM tax.** Rune diffs a keyed element tree and draws instanced GPU
   quads; idle RSS holds flat at 152 MB in one process vs 607 MB across six.
3. **AOT vs JIT warmup.** React/V8 needs warmup runs to reach steady state;
   Rune's first frame is already near steady state.

## 3. Environment caveats (read before quoting numbers)

- **Software rendering**: Xvfb has no GPU; both sides ran on lavapipe/
  SwiftShader. Absolute idle CPU is inflated for both; the ratio is what matters.
- **Chromium 157 vs bundled 156**: renderer proxy only, and only for the
  headless test. Windowed tests use the real Electron binary.
- **Cold page cache** via `drop_caches` (needs root); first-run shader/pipeline
  compile is included in cold numbers — the honest kiosk-reboot case.
- **“TESTO1” in screenshots** is tesseract OCR confusing `0`/`O`; checkRoll
  succeeded, so the typed roll was `TEST01`.
- **Early Electron E2E attempts used `--use-fake-device-for-media-stream`**
  while diagnosing the capture race below; all numbers in §1 are real-camera.
- **E2E submit rows** carry poll granularity; use the curl rows for precise
  backend cost.

## 6. Run-to-run variance note (Rune headless peak RSS)

Rune `--snap` peak RSS is rock-steady *within* a session (10/10 runs at 53 MB)
but varied *across* sessions: 53 (×10), 62 (×5), 67 (×1), 122 (×3) MB.
Chromium stayed ~244 MB throughout, so the comparison holds in every case
(2–4.5× lower). Mechanism, verified by experiment: the short-lived process's
peak is dominated by one-time init — LLVM shader compile + mesa cache load —
not steady-state use. Wiping `~/.cache/mesa_shader_cache` gave `[94, 53, 53]`
(first run recompiles, then settles); this box also runs with THP=`always`,
which amplifies mapping-size variance. The windowed numbers (§1) don't show
this: they sample a 30 s-lived process whose init cost amortizes away.

Re-run note: after the review fixes (capture generation, instant-on-error,
window-level key fallback) everything above was re-measured on the final
binary — headless 0.06–0.14 s, windowed spawn 0.24 s, full E2E green
(enter 0.08 s, capture ~1.1–1.6 s, submit ~2.3 s, dlib verdict shown).
The re-run windowed idle read higher (167–173 MB, 6 % CPU) because the box
was under heavy unrelated load at the time (Android emulator + 60 fps ffmpeg
capture); the startup and E2E-transition numbers, which are load-insensitive,
were identical. Raw re-run data: `tools/perf-windowed.json` →
`rerun_final_binary`.

## 4. Bugs found while measuring (fixed or filed)

1. **Rune port: physical keyboard dead on fresh boot (FIXED).** The view-root
   `on_key` needs a focused element; the kiosk starts with none, so keys were
   silently dropped. Fix: the same handler is now also wired to
   `AppSpec::on_key` (window-level fallback) + unit test
   (`hardware_keyboard_needs_no_focus`). Lesson: headless `Runtime` tests
   dispatch `on_press` directly and never exercise focus routing — only the
   windowed test caught it. Debug helper: `IDENTISCAN_DEBUG_KEYS=1` logs
   received keys to stderr.
2. **Electron app: Capture-before-first-frame dead-ends silently (FOUND, not
   fixed — it's the shipping app).** Clicking Capture while `videoWidth` is
   still 0 builds a 0×0 canvas whose `toBlob` never fires: no preview, no
   error, the 10 s countdown just expires. Reproduced under CDP (click at
   ~0.3 s after camera step → Timeout; click after `videoWidth>0` → works).
   Suggested guard: disable Capture until `videoWidth > 0`.
3. **Rune port: capture has no timeout (FOUND, not fixed).** `grab_frame`
   blocks on `frame()`; a wedged V4L2 device would hang the busy indicator
   until the countdown bails out. Same class as #2.
4. **Harness issues fixed along the way**: `ELECTRON_RUN_AS_NODE=1` leaked
   from the environment turned every Electron launch into Node;
   `WAYLAND_DISPLAY` made Rune open on the real desktop instead of Xvfb;
   winit ignores XSendEvent synthetic keys under Xvfb (XTEST works, clicks
   work either way); xdotool matched stale windows until launch snapshotting
   was added. tesseract OCR (vs DOM/CDP state) is accurate but slow — the
   final harness detects transitions by screenshot hash and OCRs only to label.

## 5. Reproduce

Every command below runs from the **repo root** (re-`cd` there if you wandered):

```bash
# prerequisites (Arch): sudo pacman -S xorg-server-xvfb vulkan-swrast xdotool tesseract tesseract-data-eng python-pillow
# plus: nodejs+npm, system chromium, cargo via rustup (https://rustup.rs),
# and mss for screenshots (pip install mss, or set PERF_PY) — each harness
# fails fast naming any missing helper
Xvfb :99 -screen 0 1280x800x24 &
(cd Attendance_frontend && npm install --no-audit --no-fund && VITE_SERVER=http://localhost:5003 npm run build)
(cd my-electron-app && npm install --no-audit --no-fund)   # Electron runtime the harnesses launch
(cd rune-attendance-app && cargo build --release)
(cd backend && npm install --no-audit --no-fund)           # API deps (mongoose etc.)

# instrumented Electron copy (needs my-electron-app/node_modules installed):
# measure-windowed.py electron and e2e-electron-cdp.py run here (cwd=EAPP_DIR),
# so build it BEFORE any Electron windowed/CDP step (Rune steps don't need it).
EAPP_DIR="${EAPP_DIR:-/tmp/opencode/eapp}"
rm -rf "$EAPP_DIR" && mkdir -p "$EAPP_DIR"
cp tools/eapp-perf-main.js "$EAPP_DIR/main.js"
cp my-electron-app/package.json "$EAPP_DIR/"
cp -r my-electron-app/dist "$EAPP_DIR/dist"
ln -s "$PWD/my-electron-app/node_modules" "$EAPP_DIR/node_modules"

# headless (no display needed)
python3 tools/perf-compare.py --runs 5

# windowed (needs :99): 30 s idle + interaction sampling per app
python3 tools/measure-windowed.py electron
python3 tools/measure-windowed.py rune

# full stack (needs backend deps + camera; ~10 min first time for the dlib build).
# Memory mongo lives in a scratch dir (no repo changes):
#   mkdir -p /tmp/mongo-mem && npm init -y --prefix /tmp/mongo-mem >/dev/null
#   npm install --prefix /tmp/mongo-mem mongodb-memory-server mongoose
# 1. start it and note the URI:
#      NODE_PATH=/tmp/mongo-mem/node_modules node -e \
#        "const{MongoMemoryServer}=require('mongodb-memory-server');MongoMemoryServer.create().then(m=>{console.log(m.getUri());setInterval(()=>{},1<<30);})"
#    e.g. URI=mongodb://127.0.0.1:PORT/
# 2. seed: MONGODB_URI=<uri> node tools/seed-e2e.js <photo>
# 3. face service on :5004 (same as the README at the repo root documents;
#    needs the dlib stack — on Arch: pip install -r flaskapp/requirements.txt,
#    ~10 min to compile dlib on first install):
#      (cd flaskapp && python face_recog_api.py)   # listens on 127.0.0.1:5004
# 4. node backend on :5003 (MONGODB_URI has no
#    default in backend/index.js — the backend will not connect without it):
#      MONGODB_URI=<uri> PORT=5003 SESSION_KEY=<secret> FACE_API_URL=http://127.0.0.1:5004 \
#        SCHOOL_TZ=Asia/Kolkata node backend/index.js
python3 tools/e2e-clients.py rune        # xdotool-driven, real V4L2 camera
python3 tools/e2e-electron-cdp.py        # CDP-driven; add --fake-camera if no /dev/video0
```

The instrumented copy is built from the checked-in `tools/eapp-perf-main.js`
(`title`/`show`-on-`ready-to-show` plus `console.error('[PERF] …')` markers for
the §1 in-app rows). The stock app is untouched — the `dist/` rebuild with
`VITE_SERVER` is the only repo-side build artifact change, and it is gitignored.

The stock app is untouched — the `dist/` rebuild with `VITE_SERVER` is the
only repo-side build artifact change, and it is gitignored.
