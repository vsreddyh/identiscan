# Small-box validation (TommyAngelo only, VPS untouched)

Date: 2026-12-05 | Host: TommyAngelo (Arch, glibc 2.44) | Scope: lightweight docs only — no cargo build, no docker build, no tests.

Helpers kept in-repo:

- `Dockerfile.validation` — Debian-slim COPY-only validation image
- `Dockerfile.validation-arch` — Arch-base compat image (glibc 2.44, matches host)
- `tools/validate-stub.py` — tiny backend stub (no mongo, no node), listens `0.0.0.0:5003`

Validation screenshots (host-local, not committed): `/tmp/opencode/slint-shot3-t8.png` (26 KB real UI), `/tmp/opencode/cam-frame.jpg` (15 KB).

## Verdict table

| App | Binary | Deps | 512 m cap | Headless / headfull | Peak / idle RSS | Verdict |
|---|---|---|---|---|---|---|
| Rune (`rune-attendance-app/target/release/identiscan-rune`) | 39 MB | libc only (`ldd` clean) | SURVIVES 512 m, `--snap` exit 0 | Headless PASS: 27 KB PNG, 3.3 ms/frame | Peak RSS 51 MB | ✅ Ship to small-box with GPU caveat |
| Slint (`slint-attendance-app/target/release/identiscan-slint`) | 22 MB | + fontconfig/freetype stack | NO-OOM 512 m (needs display, otherwise exits before OOM can trigger) | HEADFULL PASS under Xvfb :99, real UI screenshot | Peak ~32 MB, idle 25.3 MB flat over 16 s | ✅ Recommended — lighter than Rune |
| Tauri (`tauri-attendance-app/target/release/identiscan-tauri`) | 6.2 MB (misleading) | 7+ missing libs: webkit2gtk/gtk3/libsoup stack | CANNOT RUN, minimal-satisfy exit 127 | No run at all in slim | Idle 154 MB RSS / 164 MB HWM (when it runs elsewhere) | ❌ Do not ship to small-box |
| Backend stub (`tools/validate-stub.py`) | ~1.6 KB python | python3 only | SURVIVES 1 g | `checkRoll` / `compare` / `health` all 200 | Negligible | ✅ Contract harness for kiosk tests |

Small-box recommendation: **Slint first (22 MB, ~25–32 MB RSS), Rune second (39 MB, ~51 MB peak). Tauri out** — 500 MB+ dependency stack and 154 MB idle RSS. This also explains the VPS OOMs (mongo + node + LTO parallel on a tiny box).

## Per-app details

### Rune — survives 512 m headless

- Binary: `rune-attendance-app/target/release/identiscan-rune`, 39 MB, `ldd` = libc only.
- Test: `--snap` run under `--memory=512m`, exit 0, wrote 27 KB PNG at 3.3 ms/frame, peak RSS 51 MB.
- Requirement: headless needs `vulkan-swrast` / lavapipe (as in `Dockerfile.validation-arch`), or `/dev/dri` passthrough on real hardware. Without a software Vulkan ICD it cannot init a headless swapchain.
- Note: genuinely static-ish; only binary that runs in `debian:stable-slim` without extra libs.

### Slint — NO-OOM 512 m, HEADFULL PASS under Xvfb

- Binary: `slint-attendance-app/target/release/identiscan-slint`, 22 MB + `libfontconfig1 libfreetype6 libpng16-16 libexpat1 libuuid1` (ldd-verified, baked into `Dockerfile.validation`).
- 512 m cap: NO-OOM — binary exits with "needs display" before memory pressure matters, so the cap proves nothing headless; the real proof is the headfull run.
- Headfull PASS: `Xvfb :99`, real UI screenshot 26 KB (`/tmp/opencode/slint-shot3-t8.png`), peak ~32 MB, idle 25.3 MB flat across 16 s (no leak slope).
- Camera: `/dev/video0` passthrough PASS, captured 15 KB JPEG (`/tmp/opencode/cam-frame.jpg`).
- Stub backend: contract endpoints 200 against `tools/validate-stub.py` (run used port 5009; stub default is 5003 — single stub serves all, just align the kiosk env/flag).
- Benign warnings only: xkbcommon / locale warnings under Xvfb, no functional impact.
- Required env (Wayland host fix): `env -u WAYLAND_DISPLAY WINIT_UNIX_BACKEND=x11` — without unsetting `WAYLAND_DISPLAY`, winit tries Wayland and fails under Xvfb.

### Tauri — cannot run, do not ship

- Binary: `tauri-attendance-app/target/release/identiscan-tauri`, 6.2 MB — size is misleading (dynamically links the webview stack).
- Missing in slim: 7+ libs (webkit2gtk, gtk3, libsoup and transitive). Minimal-satisfy attempt still exit 127.
- Full stack needs ~500 MB+ of system libs; idle footprint 154 MB RSS / 164 MB HWM when it does run.
- Verdict: explains VPS OOMs (mongo + node + LTO parallel + webview = dead on small-box). Keep Tauri off small-box targets.

### Backend stub (python) — survives 1 g

- `tools/validate-stub.py`: stdlib-only `http.server`, no mongo, no node.
- Contract: `GET /admin/checkRoll?roll=TEST01 → {"exists": true}`, `POST /admin/compare (multipart roll+jpeg) → {"match": true}`, `GET /health → {"ok": true}` — all 200 under a 1 g-capped container.
- Purpose: lets the Rust kiosk binaries prove their HTTP contract without dragging the real backend into the memory-capped box.

## Headfull method (Xvfb, copy-pasteable pattern)

```bash
Xvfb :99 -screen 0 1280x800x24 &
XVFB_PID=$!
sleep 1
env -u WAYLAND_DISPLAY WINIT_UNIX_BACKEND=x11 DISPLAY=:99 \
  ./slint-attendance-app/target/release/identiscan-slint &
APP_PID=$!
sleep 8
scrot /tmp/opencode/slint-shot3-t8.png   # or: import -window root ...
kill $APP_PID; kill $XVFB_PID
```

Pitfalls:

- `env -u WAYLAND_DISPLAY` is mandatory on Wayland hosts; `WINIT_UNIX_BACKEND=x11` forces winit onto the Xvfb display.
- `pgrep $!` pitfall: after `cmd &`, `$!` is already the PID — do **not** wrap it in `pgrep` (which pattern-matches names and returns the wrong thing / empty). Use `kill $!` or save `APP_PID=$!` directly. `pgrep -f <name>` only as a fallback check.
- Run validation containers **sequentially** with `--memory` caps, never parallel — parallel runs (esp. LTO/cargo) are what OOMed the VPS.

## Deployment notes

- **glibc mismatch (Arch → Debian-slim):** Arch-built binaries (glibc 2.44) fail on `debian:stable-slim` (glibc 2.41) with `GLIBC_2.43/2.44 not found`. Rune (libc-only) still ran where tested via the Arch compat image; Slint/Tauri need attention. Fix: rebuild on Debian (or Debian container) or switch to a musl target for slim images. `Dockerfile.validation` documents the slim dep set; `Dockerfile.validation-arch` documents the Arch compat set (`fontconfig freetype2 python vulkan-icd-loader vulkan-swrast`).
- **Vulkan headless:** Rune headless requires `vulkan-swrast`/lavapipe in the image or `/dev/dri` passthrough (`--device=/dev/dri`) on real kiosk hardware.
- **Ports:** stub default `:5003`; Slint headfull validation run used `:5009`. Align via env/flag — the stub serves `checkRoll`/`compare`/`health` on whichever port you start it.
- **Images:** Debian-slim COPY-only image ~295 MB; Arch compat image ~1.1 GB (removed after validation to reclaim space).
- **Host pressure was external, not the binaries:** qemu ~1.75 GB, Gradle daemons, Zen browser, swap 13/15 GB in use during validation. The 25–51 MB kiosk RSS numbers held despite that.

## Cleanup

- Removed the 1.1 GB Arch validation image after checks; slim COPY-only image (~295 MB) is reproducible from `Dockerfile.validation` + prebuilt release binaries (no cargo build inside the Dockerfile).
- Screenshots left host-local under `/tmp/opencode/` (`slint-shot3-t8.png`, `cam-frame.jpg`) — intentionally not committed.
- Host left clean: no lingering Xvfb / stub / capped containers (verify with `ps aux | grep -E 'Xvfb|validate-stub' ; docker ps -a`).

## Suggested next steps

1. Decide ship vehicle: Slint default, Rune fallback (both validated; Tauri excluded).
2. Add a Debian-based (or musl) release build job so slim images don't hit the glibc 2.44 → 2.41 wall.
3. Promote `tools/validate-stub.py` contract into CI (checkRoll/compare/health 200) as a cheap kiosk gate.
4. Document `/dev/dri` vs `vulkan-swrast` selection per deployment site; keep `--memory=512m` sequential-run discipline for all future small-box checks.
