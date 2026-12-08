# Identiscan Tauri attendance kiosk

Tauri v2 shell around the stock Attendance React bundle
(`my-electron-app/dist`, the same production build Electron loads). Same
flow as the shipping kiosk, with WebKitGTK replacing Chromium.

enter-roll (on-screen + physical keyboard) → `GET /admin/checkRoll` →
camera (10 s auto-cancel) → capture / preview (10 s auto-cancel) →
`POST /admin/compare` (multipart `rollNumber` + `photo`) → success (3 s
auto-reset).

## Layout

- `src/main.rs` — thin Tauri entry point; the React app supplies the UI.
- `tauri.conf.json` — window (`Identiscan`, 800×600) and
  `frontendDist: ../my-electron-app/dist`.
- `capabilities/default.json` — Tauri v2 capability set.
- `icons/` — bundle icons.

## Build / run

The frontend bundle must exist first and must be built with the backend URL
baked in (the Vite app reads `VITE_SERVER` at build time):

```sh
(cd ../Attendance_frontend && npm install --no-audit --no-fund && VITE_SERVER=http://localhost:5003 npm run build)  # produces ../my-electron-app/dist/ via vite outDir
(cd ../my-electron-app && npm install --no-audit --no-fund)  # Electron runtime the harness launches
cargo build --release
./target/release/identiscan-tauri
```

**`custom-protocol` is required.** `Cargo.toml` enables
`tauri = { version = "2", default-features = false, features = ["wry",
"x11", "compression", "custom-protocol", "dynamic-acl", "dbus"] }`.
Without `custom-protocol` Tauri treats a
release binary as development mode (`tauri::is_dev()`), ignores
`frontendDist`, and navigates to `devUrl` (`http://localhost:1420`) — a
blank “connection refused” page. Keep the feature set as documented for
every release build (`dbus` is OS theme detection, not notifications).

## Camera support

The React bundle calls `navigator.mediaDevices.getUserMedia`, so capture
goes through WebKitGTK → GStreamer, not V4L2 directly. WebKitGTK needs the
GStreamer `v4l2src` plugin (Arch: `gst-plugins-good`; Debian/Ubuntu:
`gstreamer1.0-plugins-good`) or a running PipeWire daemon:

```sh
gst-inspect-1.0 v4l2src   # must print an element, not "No such element"
```

On a host without it, `/dev/video0` can be perfectly healthy while Tauri
shows “Could not access camera. Please check permissions.” in ~0.1 s. That
is a host plugin gap, not an app bug; Rune/Slint bypass GStreamer via
nokhwa/V4L2 and still capture. Without root, the plugin can be provided
per-user by extracting `gst-plugins-good` into
`~/.local/share/gstreamer-1.0/plugins` (GStreamer's default user scan dir,
visible to the WebKit WebProcess).

Media permission is handled in `src/main.rs`: WebKitGTK auto-denies
`getUserMedia` unless the embedder answers `permission-request`, so the
release build allows Camera/Microphone via `on_permission_request`. A
binary built without it rejects the camera even with `v4l2src` present.

## Benchmarks

Measured by `tools/measure-tauri.py` (windowed startup/idle/interaction)
and `tools/e2e-tauri.py` (Xvfb E2E plus the camera capability check). See
`tools/PERF_REPORT.md` and `tools/perf-windowed.json`.
