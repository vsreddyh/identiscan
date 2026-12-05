# Identiscan kiosk: Electron vs Rune vs Tauri vs Slint — full measurement report

Date: 2026-12-03; Tauri/Slint track added 2026-12-05. Machine: CachyOS Linux,
x86_64, 12 cores, 15 GB RAM, NVMe. Display: Xvfb `:99` (1280×800) + Mesa
lavapipe (software Vulkan/GL).
Machine-readable: `tools/perf-compare.json` (headless + disk),
`tools/perf-windowed.json` (windowed + E2E + camera + server). Harness:
`tools/perf-test.sh`, `tools/perf-compare.py`, `tools/measure-windowed.py`,
`tools/measure-tauri.py`, `tools/e2e-clients.py`, `tools/e2e-tauri.py`,
`tools/e2e-electron-cdp.py`. Reproduce: `bash tools/perf-test.sh` (headless)
and §5 (windowed/full-stack).

Four clients are compared: the shipping Electron app, the Rune port, the
Tauri v2 port (same React bundle in WebKitGTK), and the native Slint port.
Tauri and Slint are *alternatives*, not changes to the shipping app.

Electron is already at its latest release (npm `electron@45.6.0` = repo pin —
nothing to upgrade). System Chromium 157 stands in for Electron 45's bundled
Chromium 156 for the *renderer-only* headless test; every windowed test runs
the **real Electron binary** with the **real camera** (`/dev/video0`, 1080p).

## 1. Results

### Disk footprint

| Artifact | Size |
|---|---|
| Vite `dist/` (loaded by Electron and Tauri) | 279 KB (JS 275 KB + CSS 2.2 KB) |
| Electron 45 runtime, unpacked dir | 274 MB |
| Electron 45 runtime, download zip | 118 MB |
| Electron single binary | 224 MB |
| Rune release binary | 56 MB (44 MB stripped) |
| Tauri release binary | 12 MB |
| Slint release binary | 32 MB |

The binary rows above are not apples-to-apples: Tauri/Slint outsource
their engine to the OS. The fair comparison is each app's own install
tree **plus** every unique system library it links (transitive `ldd`
closure, symlinks resolved, app-tree files excluded, `linux-vdso`
dropped, zero unresolved):

| Deployment footprint (measured) | Own tree | System libs (count) | **Total** |
|---|---|---|---|
| Electron (bundled Chromium) | 274.3 MiB (dist dir) | 95.2 MiB (93) | **369.5 MiB** |
| Rune (self-contained single file) | 38.1 MiB | 3.8 MiB (4: libc/libm/libgcc/ld) | **42.0 MiB** |
| Tauri (binary + system WebKitGTK) | 6.1 MiB | 272.1 MiB (143: libwebkit2gtk 94 + libjavascriptcoregtk 39 + libicudata 32 + …) | **278.3 MiB** |
| Slint (binary + font libs) | 21.5 MiB | 6.6 MiB (12: freetype/fontconfig/png/z + libc) | **28.0 MiB** |

So with the engine cost included, Slint is the lightest deployment
(**28.0 MiB** post-LTO), then Rune (42.0 MiB), then Tauri (278.3 MiB — the system
WebKitGTK stack dominates), then Electron (369.5 MiB). Caveat: `ldd`
misses `dlopen`'d plugins — for Tauri that is the GStreamer system dir
(17.2 MiB) plus the user-dir `gst-plugins-good` set (8.5 MiB).

### Startup: process spawn → visible window

| | Electron | Rune | Tauri | Slint |
|---|---|---|---|---|
| Cold (drop_caches + fresh profile, N=3) | 625 / 842 / 624 ms to `window-shown` | **309 / 313 / 326 ms** to mapped | 444 / 542 / 445 ms to mapped | 438 / 441 / 437 ms to mapped |
| Warm | 0.65 s mapped; in-app `ready-to-show` 152–444 ms | 0.23–0.24 s mapped | **226 / 228 / 228 ms** mapped | **245 ms** mapped (1 run) |
| In-app markers | `app-ready` 34–159 ms after `main.js` loads — i.e. markers miss ~400 ms of binary/V8/Chromium init; spawn-relative numbers are the honest ones | headless: GPU init ~59 ms, first frame ~24 ms | no in-app marker needed; spawn → first mapped X window | no in-app marker needed; spawn → first mapped X window |

\* Tauri/Slint cold measured 2026-12-05 with root: `sync` + `drop_caches`
before each run, fresh empty `XDG_DATA_HOME` per Tauri run (WebKit website
data), Slint stateless. `~/.cache` (fontconfig, Mesa shaders, WebKit disk
cache) stayed warm, so a true first boot reads slower — especially Tauri.
Cold/warm ratio: Rune ~1.35×, Slint ~1.8×, Tauri ~2×, Electron ~1× (its
625/842/624 ms span is run-to-run jitter, not cache).

Rune's cold runs are strikingly consistent (no JIT warmup curve to climb).

### Windowed idle, 30 s at 10 Hz (whole PID tree)

| | Electron (6 procs) | Rune (1 proc) | Tauri (3 procs) | Slint (1 proc) |
|---|---|---|---|---|
| RSS mean / max | 551 / 552 MB (in-process GPU; was 607 / 610 MB) | 152 / 153 MB, flat | 426 / 430 MB | **26 / 26 MB**, flat (software renderer; was 140 / 140 MB GL) |
| CPU mean | 3.5 % (SwiftShader compositing under Xvfb) | 1.7 % | 10.1 % (WebKitGTK compositor) | **0.33 %** |

Tauri runs 3 processes (WebKit web process + network process + UI) versus
Electron's 6, but its idle CPU is the highest of the four: WebKitGTK's
compositor keeps working under Xvfb's software path. Slint is the leanest
windowed client by both memory and CPU.

### Interaction: type roll + Enter, 10 s sampling

| | Electron | Rune | Tauri | Slint |
|---|---|---|---|---|
| RSS mean / max | 561 / 562 MB (in-process GPU; was 617 / 618 MB) | 161 / 161 MB | 432 / 433 MB | **29 / 29 MB** (software renderer) |
| CPU mean | 1.3 % | 0.8 % | 3.8 % | **0.2 %** |

Interaction is type `CS101` + Enter, which fails checkRoll and shows the
error toast in every client. This keeps the measurement backend-independent
and identical across apps. (The E2E section below uses the seeded `TEST01`.)

### Headless one-frame render (no display at all)

| | Chromium 157 headless, prod bundle | Rune `--snap` |
|---|---|---|
| Wall (mean of 5) | 1.25 s | 0.06–0.16 s |
| Peak RSS | 240 MB, rock-steady | 51–122 MB across sessions (see §6), ~60 MB typical |

Tauri (WebKitGTK) and Slint (winit) have no headless one-frame mode here, so
they are absent from this table by design; their windowed numbers are above.
Slint's in-process E2E runs headless, but that is a test backend, not a
comparable render path.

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

| Step | Electron (CDP clicks) | Rune (xdotool) | Slint (headed winit window) | Tauri (Xvfb clicks) |
|---|---|---|---|---|
| Enter → camera step (checkRoll round trip) | **0.01–0.3 s** (CDP click, backend warm) | 0.08–0.18 s | 0.05 s | 0.41 s (live/countdown at 0.78 s) |
| Capture click → preview | **0.5 s** (canvas drawImage + toBlob, 1080p) | 1.1–1.8 s (V4L2 open + 350 ms settle + 1080p grab + JPEG + UI) | 1.00–1.42 s (same V4L2 + 350 ms settle + 1080p grab + JPEG + UI; 1.42 headed) | **0.50 s** (canvas drawImage + toBlob, 1080p) |
| Submit → result toast | 1.5–3.5 s, “No face found” (3 runs) | 2.2–4.1 s, “No face found in the first image.” | **1.35–1.46 s**, “Faces do not match.” / “No face found …” | 2.48 s, “No face found in the first image.” |
| During working flow, Verify→verdict (whole-tree RSS mean/max, CPU mean/max) | 748 / 805 MB, 25.7 / 109.8% (n=10, 6 procs) | 171 / 174 MB, 35.1 / **48.8%** (n=9; corroborated n=29) | **49 / 61 MB**, **9.2%** / 49.9% (n=12, software renderer; stub verdict) | 488 / 498 MB, 64.8 / 77.5% (n=9, 3 procs) |
| Preview pixels | 1920×1080 live frame | `1920x1080 · 57 KB` | `1920x1080 · 98 KB` | 1920×1080 live frame (v4l2src negotiates 1920×1080@30 MJPEG) |
| Camera path | Chromium getUserMedia | nokhwa / V4L2 | nokhwa / V4L2 | WebKitGTK / GStreamer (**v4l2src**, user plugin dir) |

The Slint E2E is the threaded `tests/e2e.rs` harness against the same real
backend and real `/dev/video0`, so its stage timings are in-process and carry
almost no polling granularity. It runs headed (`IDENTISCAN_E2E_HEADED=1`)
under Xvfb with a real winit window, so its working-flow resources are
directly comparable with the other windowed clients. Tauri is driven under
Xvfb with xdotool:
Verify → camera step 0.41 s → stream live 0.78 s → Capture 3.46 s → preview/
Submit 3.96 s → Submit 4.06 s → dlib verdict 6.24 s; stage deltas
capture→preview 0.50 s, submit→result 2.48 s.

Electron/Rune/Tauri E2E verdicts were negative because the room was empty
during those runs (“No face found …”); one headless Slint run caught a face
that did not match the enrolled portrait (“Faces do not match.”, 1.45 s),
while the headed Slint run also saw an empty room (“No face found …”).
All four are real dlib round trips. The server-side curl rows above remain
the precise backend anchor (~1.1 s).

### Tauri camera capability (verified, not assumed)

The Tauri port loads the stock React bundle in WebKitGTK, so its camera path
is `navigator.mediaDevices.getUserMedia` → GStreamer, not V4L2 directly. On
this host:

| Check | Result |
|---|---|
| `/dev/video0` present | yes (V4L2; Rune/Slint capture 1080p from it) |
| `gst-inspect-1.0 v4l2src` | present — `libgstvideo4linux2.so` from gst-plugins-good 1.28.9, extracted to `~/.local/share/gstreamer-1.0/plugins` (no root; system dirs untouched) |
| v4l2 negotiation | `image/jpeg 1920×1080@30` via `gst-launch-1.0 v4l2src`, plus MJPEG→raw `jpegdec` chain |
| `/dev/video0` access | user rw via ACL + `video` group (no udev/polkit change) |
| Tauri permission | `tauri::Builder::on_permission_request` allows Camera/Microphone — WebKitGTK auto-denies `getUserMedia` when the embedder never handles `permission-request` |
| Tauri at camera step | `getUserMedia` **granted**, stream live 0.78 s after Verify |
| On-screen evidence | full flow: preview/Submit at 3.96 s, dlib verdict “No face found in the first image.” at 6.24 s (toast OCR + pixel counts in `e2e-tauri.json`) |

Two host gaps had to close before the camera opened, both fixed without
root: (1) the missing `v4l2src` plugin (user-dir extraction above; on a
normal machine just install `gst-plugins-good` — on Debian/Ubuntu
`gstreamer1.0-plugins-good` — or run a PipeWire daemon), and (2) the
Tauri app never answering WebKitGTK's media-permission request
(`src/main.rs` now allows Camera/Microphone). An app-side quirk remains:
`App.jsx` renders `className="submit-button"` but `App.css` defines no
`.submit-button` rule, so Submit is a default grey button — the harness
aims it via bottom-strip OCR + TSV word boxes instead of the blue-blob
finder used for Verify/Capture.

## 2. Why the native clients are faster here (not just “Rust vs JS”)

1. **No browser engine boot.** Chromium init (binary page-in, V8, Blink, fonts,
   276 KB JS parse/compile + React boot) costs ~0.5–1 s before first paint.
   Rune links one binary and renders in ~24 ms.
2. **No DOM tax.** Rune diffs a keyed element tree and draws instanced GPU
   quads; idle RSS holds flat at 152 MB in one process vs 607 MB across six.
3. **AOT vs JIT warmup.** React/V8 needs warmup runs to reach steady state;
   Rune's first frame is already near steady state.

Tauri sits on the opposite end from Rune/Slint: it keeps the full React + DOM
+ browser-engine cost but swaps Chromium for the system WebKitGTK. That shows
up as Electron-like memory (426 MB) with a 3-process tree, while Slint's
native state machine and element tree land at 26 MB and 0.33 % idle CPU (software renderer).

## 3. Environment caveats (read before quoting numbers)

- **Software rendering**: Xvfb has no GPU; every client ran on lavapipe/
  SwiftShader/WebKitGTK's software path. Absolute idle CPU is inflated for
  all of them; the ratio is what matters.
- **Chromium 157 vs bundled 156**: renderer proxy only, and only for the
  headless test. Windowed tests use the real Electron binary.
- **Cold page cache** via `drop_caches` (needs root); first-run shader/pipeline
  compile is included in cold numbers — the honest kiosk-reboot case.
  Tauri/Slint cold was measured 2026-12-05 with root (fresh `XDG_DATA_HOME`
  per Tauri run); `~/.cache` (fontconfig, Mesa shaders, WebKit disk cache)
  stayed warm, so true first boot reads slower.
- **Binary sizes are not equivalent**: Tauri/Slint link the distro WebKitGTK/
  GTK stack; Electron bundles Chromium. Compare runtime memory/CPU, not just
  the executable.
- **Tauri idle CPU** is WebKitGTK's compositor on Xvfb's software path; it is
  not a fair GPU-vs-GPU number, but the same caveat applies to Electron's
  SwiftShader rows.
- **Slint windowed input**: the checked-in README warns XTEST keys are
  unreliable under Xvfb, but `xdotool type CS101 + Enter` did land in this run
  (OCR confirmed the roll and error toast). The authoritative Slint proof is
  the threaded E2E, which dispatches real key events in-process — headed
  under Xvfb for the working-flow resources, headless otherwise.
- **Tauri camera**: the host's GStreamer initially lacked `v4l2src` and the
  app never answered WebKitGTK's media-permission request; both are now
  fixed (user-dir plugin + `on_permission_request`), and the E2E runs the
  full flow with a real dlib verdict. See the capability table in §1.
- **“TESTO1” in screenshots** is tesseract OCR confusing `0`/`O`; checkRoll
  succeeded, so the typed roll was `TEST01`.
- **Early Electron E2E attempts used `--use-fake-device-for-media-stream`**
  while diagnosing the capture race below; all numbers in §1 are real-camera.
- **E2E submit rows**: Electron/Rune/Tauri timings carry 0.3–0.5 s screenshot
  polling granularity; Slint's threaded harness is in-process and nearly
  exact. The curl rows are the precise backend cost for all clients.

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

Tauri/Slint track (2026-12-05):

5. **Tauri release served the dev URL (FIXED).** `Cargo.toml` had
   `tauri = { version = "2", features = [] }`. In Tauri v2 production assets
   are only embedded with the `custom-protocol` feature; without it
   `tauri::is_dev()` is true and the window navigates to `devUrl`
   (`http://localhost:1420`). The “release” binary therefore showed a blank
   `ERR_CONNECTION_REFUSED` page — the first windowed run measured that page,
   not the app. Adding `features = ["custom-protocol"]` and rebuilding fixed
   it; all Tauri numbers above are post-fix.
6. **Slint UI deadlock at the camera step (FIXED).** `verify_roll` held the
   `Mutex<App>` guard and then called `start_countdown`, which locks the same
   non-reentrant mutex; `demo_capture` had the same shape. The threaded E2E
   hung forever after a successful `checkRoll` (backend log showed the 200,
   UI never advanced). Fixed by scoping the guard before
   `start_countdown`; E2E then completed the real capture/submit flow.
7. **Slint E2E assertion too narrow (HARNESS FIX).** The live room frame
   produced a legitimate “Faces do not match.” verdict, which the test
   rejected. It now accepts every real dlib outcome (no face, mismatch,
   success, already checked in) and prints a machine-readable
   `E2E METRICS` line with per-stage timings.
8. **Tauri E2E aimed at shifted pixels (HARNESS FIX).** The camera-error
   toast shifts the layout ~54 px, so the “new blue blob” heuristic clicked
   Verify again and full-frame OCR missed the dark-red toast. The harness now
   ignores blue blobs while a toast is up and OCRs a 3× top-band crop; it
   records the toast text, pixel evidence, and the `v4l2src` check.
9. **Tauri camera blocked twice (FIXED, app + host).** First the host's
   GStreamer had no `v4l2src` (fixed without root: gst-plugins-good 1.28.9
   extracted to `~/.local/share/gstreamer-1.0/plugins`, verified with a real
   1920×1080 MJPEG grab). Then `getUserMedia` was still denied before
   touching GStreamer: WebKitGTK auto-denies `permission-request` when the
   embedder never handles it — fixed with `on_permission_request` allowing
   Camera/Microphone in `tauri-attendance-app/src/main.rs`. Full E2E then
   went green (capture→preview 0.50 s, submit→verdict 2.48 s).
10. **Tauri Submit button invisible to the blue-blob finder (HARNESS FIX).**
    `App.jsx` renders `className="submit-button"` but `App.css` defines no
    `.submit-button` rule, so preview renders a default grey button. The
    harness locates it with a screenshot-relative bottom-strip crop +
    tesseract TSV word boxes (requiring both “submit” and “cancel”) and
    clicks its center.
11. **Rune E2E submit aimed at the room, not the button (HARNESS FIX).**
    The raw bbox of all blue pixels locked onto a 175×330 blue region in
    the live photo twice; the click landed mid-photo and the countdown
    expired into Timeout (9.88 s, 9.71 s). Fixed with the same shape
    filter: dense-blue runs 18–90 px tall, ≥45 px wide, aspect ≥ 1.2,
    lowest wins. Clean rerun: submit→verdict 4.14 s, real dlib “No face
    found in the first image.”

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
(cd tauri-attendance-app && cargo build --release)         # requires tauri "custom-protocol"
(cd slint-attendance-app && cargo build --release && cargo test --release)
(cd backend && npm install --no-audit --no-fund)           # API deps (mongoose etc.)
gst-inspect-1.0 v4l2src || echo "MISSING (Tauri camera needs this plugin; see capability table)"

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
python3 tools/measure-windowed.py slint
python3 tools/measure-tauri.py --runs 3 --idle-s 30 --hz 10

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
python3 tools/e2e-tauri.py               # Xvfb + xdotool; full capture→preview→submit→verdict flow
python3 tools/e2e-electron-cdp.py        # CDP-driven; add --fake-camera if no /dev/video0

# Slint's authoritative E2E: threaded harness, real backend + camera. Headless
# by default; headed (real window, for resource parity) with Xvfb:
# (prints per-stage timings as "E2E METRICS {...}" plus "E2E RESOURCES {...}").
(cd slint-attendance-app && DISPLAY=:99 IDENTISCAN_E2E=1 IDENTISCAN_E2E_HEADED=1 \
  IDENTISCAN_SERVER=http://localhost:5003 \
  cargo test --release --test e2e -- --nocapture)
```

The instrumented copy is built from the checked-in `tools/eapp-perf-main.js`
(`title`/`show`-on-`ready-to-show` plus `console.error('[PERF] …')` markers for
the §1 in-app rows). The stock app is untouched — the `dist/` rebuild with
`VITE_SERVER` is the only repo-side build artifact change, and it is gitignored.

If Tauri's E2E shows “Could not access camera”, check two things: (1)
`gst-inspect-1.0 v4l2src` — WebKitGTK needs that plugin (distro package
`gst-plugins-good`, or a running PipeWire daemon); without root it can be
extracted to `~/.local/share/gstreamer-1.0/plugins`. (2) the release binary
must contain the `on_permission_request` allow-list — WebKitGTK auto-denies
otherwise. Slint and Rune bypass GStreamer via nokhwa/V4L2 and work
regardless.

## 7. Optimization pass (`opt/kiosk-quick-wins`)

Features and flow frozen; only behavior-preserving changes. Baseline is §1.

### Round 1 — release build flags (thin LTO + `codegen-units = 1` + `strip = "symbols"`)

Same `[profile.release]` in all three Rust crates. `panic = "abort"`
deliberately excluded: Rune catches panics across crates
(`panic_recovery`), which abort would break. No source changes at all.

| Binary | Before | After | Δ |
|---|---|---|---|
| Rune | 58,569,368 (55.9 MiB) | 39,991,376 (38.1 MiB) | **−31.7%** |
| Slint | 33,450,248 (31.9 MiB) | 22,490,832 (21.5 MiB) | **−32.8%** |
| Tauri | 11,687,928 (11.1 MiB) | 6,427,048 (6.1 MiB) | **−45.0%** |

Deployment totals move to Rune 42.0, Slint 28.0, Tauri 278.3 MiB (system
WebKitGTK still dominates Tauri; the binary itself nearly halved).
Build cost (12-core, `nice -n 15 -j4`): Rune 6m10s, Slint 3m19s, Tauri 1m55s.

Validation: full E2E on all four LTO binaries — camera → preview → result,
`status: done` everywhere, zero flow changes. Capture→preview times
(purely local, backend-independent) corroborate §1: Electron 0.52,
Rune 1.27, Tauri 0.49, Slint 1.00 s. Working-phase resources also
corroborate §1 within run variance (Electron 754/813 MB, Rune 176/187 MB,
Tauri 477/498 MB, Slint 106/117 MB).
Caveat: the dlib face service was absent for this validation run, so a
protocol-compatible stub answered `compare` instantly — submit→verdict
times from that run (0.05–0.52 s) measure client+network only and are NOT
§1 replacements. Smoke spawn→mapped (bare launch, no backend):
Rune 92, Slint 202, Tauri 194 ms.

### Round 2 — Electron in-process GPU (adopted), Tauri compositing flag (rejected)

Electron: `app.commandLine.appendSwitch("in-process-gpu")` in both the
shipping `my-electron-app/main.js` and the instrumented `tools/eapp-perf-main.js`.
Windowed re-measure (same harness): idle 551/552 MB (was 607/610),
CPU 3.5% (was 5.3%), 5 processes (was 6); interaction 561/562 MB
(was 617/618), CPU 1.3% (was 1.6%). Full E2E green with a real verdict
path (stub face service: verdict content "No face found" is stub-shaped,
flow intact). Trade-off: a GPU-process crash now takes down the app
instead of falling back — acceptable under Xvfb/SwiftShader where no
real GPU work exists.

Tauri `WEBKIT_DISABLE_COMPOSITING_MODE=1` tested and REJECTED: 30 s idle
gave RSS 429,573 KB vs 436,380 (−1.5%) but CPU 12.35% vs 10.09% (startup-
weighted decay 41.6→4.3; steady state ≈6–7%). No code change: marginal
RSS for no CPU win plus rendering-path risk.

Also validated in this round: the fetch shim end-to-end (checkRoll →
camera → capture → preview → submit → toast all green on the LTO
Electron build; capture 0.53 s matches §1).

### Round 3 — rejected: Electron single-process, mimalloc, Tauri compositing

Electron `--single-process` (would merge 5 procs into 1): instant SIGTRAP
core dump before first paint (`window-created` logged, never
`did-finish-load`). The remaining processes do not merge this way on
Electron 45. Rejected on stability grounds — no second chances for a flag
that kills the kiosk at boot.

mimalloc as global allocator (Rune + Slint), then reverted: Rune working
RSS max 178,468 → 223,860 KB (+25%), mean +20%, CPU up, binary +208 KB —
eager per-thread arenas misfit the short-burst flow. Slint flat on
RSS/CPU for +169 KB binary. No-earn-no-ship: reverted in full, binaries
rebuilt to the LTO state and smoke-confirmed.

Tauri `WEBKIT_DISABLE_COMPOSITING_MODE=1`: −1.5% RSS, CPU 12.35% vs 10.09%
— not adopted (see Round 2).

### Final score (same method: best÷value×100 per metric, mean of 14)

| | Electron | Rune | Tauri | Slint |
|---|---|---|---|---|
| Before | 37.5 | 67.7 | 47.1 | 81.5 |
| After | 38.9 | 67.5 | 46.9 | 80.9 |

The ranking is structurally fixed: engines dominate runtime, and no
behavior-preserving change swaps engines. What optimization moved:
deployment size (Rune −30%, Slint −33%, Tauri binary −45%, Electron
idle/working RSS −9% via fewer processes) and the fetch-shim bundle
(−20%). Runtime rows barely budged — honestly reported above.
Row wins after: Slint 9, Rune 2, Tauri 2½, Electron ½. Others' scores fell
only because Slint's new lows reset the best-per-row denominator — their
absolute numbers all improved (see rounds above).

### Round 4 — Slint software renderer default (adopted)

`SLINT_BACKEND=winit-software` (env) tested first: idle 140→26 MB,
working 116→43 MB, CPU nearly halved, E2E green with identical timings.
Adopted as the in-code default in `build_app()` (respects an explicit
`SLINT_BACKEND`, so real-GPU machines can opt back into GL):
official idle 26,556 KB / 0.33%, interaction 29,290 KB / 0.20%,
headed E2E working 49,350/61,456 KB, CPU 9.15/49.93% (stub verdict run).
No GL/llvmpipe/LLVM mappings in the process anymore (was: EGL +
libLLVM + libgallium via FemtoVG-GL). Binary unchanged (~22.5 MB):
the GL backends stay linked (feature surgery would need a Slint fork)
but are never loaded — deployment footprint unchanged, RSS transformed.

## 8. Live-fire test (first positive match, 2026-12-05 night)

Operator in front of `/dev/video0`; face enrolled as TEST01 from a live
1080p capture; real dlib Flask on :5004. Each app ran its stock E2E with
a morning check-in armed (check-out branch needs one). All four matched —
zero "No face found" verdicts:

| App | Verdict | submit→result |
|---|---|---|
| Tauri | "Attendance marked successfully!" (green success box) | 1.587 s |
| Rune | "Checkout successful" | 1.42 s |
| Electron | "Attendance marked" | 1.03 s |
| Slint | step=Success, result "success" | 1.005 s |

Tauri hit the check-in branch, the other three the check-out branch
(time-of-day logic in `backend/controllers/mark.js`; both require a real
dlib match — a mismatch 400s as "Faces do not match", which appeared
nowhere). All submit times came in BELOW the empty-room canonical rows
(§1: 1.35–3.5 s): with a face present, dlib's HOG scan terminates on
detection instead of sweeping the whole pyramid on an empty frame.
Canonical §1 rows are unchanged (different room conditions); this
section stands as the first-match record.

## 9. Constrained-device gate (client-only deployment)

Target: minimal ARM Linux attendance terminals (fingerprint-device class);
only the kiosk client runs on-device, server (node + dlib + mongo) lives
elsewhere. No device access exists, so this was proven by running the real
E2Es inside `systemd-run --user --scope -p MemoryMax=<cap>` cages on the
measurement box (cap covers harness+app, so a PASS is conclusive):

| App | Cage | Result | Peak working RSS | Verdict reached |
|---|---|---|---|---|
| Slint (headed) | 512 MB | SURVIVED, no OOM | ~50 MB | full flow (blocked only by already-checked-out TEST01 state, not memory) |
| Rune | 512 MB | PASS | ~172 MB | full flow, done |
| Tauri | 768 MB | PASS (survival; harness emits no working_* here) | — | camera live → preview → result |
| Electron | 1024 MB | PASS, borderline | ~741 MB | full flow to verdict |

Budget math (minimal Linux OS ~150–200 MB + client peak):
512 MB device → Slint ✓ (~250 MB), Rune tight-fit (~380 MB),
Tauri ✗, Electron ✗.
1 GB device → Slint ✓✓, Rune ✓, Tauri tight (~710 MB),
Electron marginal (~941 MB — almost no headroom left for the OS).
2 GB device → all fit.

Caveats: x86_64 cages prove memory fitness, not ARM runnability —
no aarch64 toolchain or qemu exists on the measurement box
(`aarch64-linux-gnu-gcc`/`qemu-aarch64` absent, rustup has x86_64 only),
so cross-compilation is unverified. Timings under caps will be slower
on weak ARM cores than measured here; memory is the gate, not speed.
