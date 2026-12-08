// Instrumented COPY of my-electron-app/main.js for windowed perf measurement.
// NOT used by the packaged app. Adds stderr [PERF] timing markers and a fixed
// window title so the harness (tools/measure-windowed.py) can find the window.
// Usage (see tools/PERF_REPORT.md section 5); EAPP_DIR defaults to
// /tmp/opencode/eapp and all harnesses honor an exported EAPP_DIR instead:
//   EAPP_DIR="${EAPP_DIR:-/tmp/opencode/eapp}"
//   rm -rf "$EAPP_DIR" && mkdir -p "$EAPP_DIR"
//   cp tools/eapp-perf-main.js "$EAPP_DIR/main.js"
//   cp my-electron-app/package.json "$EAPP_DIR/"
//   cp -r my-electron-app/dist "$EAPP_DIR/dist"
//   ln -s "$PWD/my-electron-app/node_modules" "$EAPP_DIR/node_modules"
const { app, BrowserWindow } = require("electron");

// Same flags as the shipping my-electron-app/main.js so measurements
// reflect the real app: in-process GPU saves ~50 MB idle RSS (6 -> 5 procs)
// under Xvfb/SwiftShader with no UI change; the small-device switches
// (dev-shm, first-run, renderer limit, background services off, extended
// Translate/MediaRouter feature disable, shader disk cache off) likewise.
// Measured: same RSS, ~0.6pp less idle CPU, ~2x faster cold spawn.
app.commandLine.appendSwitch("in-process-gpu");
app.commandLine.appendSwitch("disable-dev-shm-usage");
app.commandLine.appendSwitch("no-first-run");
app.commandLine.appendSwitch("no-default-browser-check");
app.commandLine.appendSwitch("renderer-process-limit", "1");
app.commandLine.appendSwitch("disable-background-networking");
app.commandLine.appendSwitch("disable-domain-reliability");
app.commandLine.appendSwitch("disable-component-update");
app.commandLine.appendSwitch("disable-default-apps");
app.commandLine.appendSwitch("disable-extensions");
app.commandLine.appendSwitch("disable-gpu-shader-disk-cache");
app.commandLine.appendSwitch("disable-features", "Translate,MediaRouter,AutofillServerCommunication,CalculateNativeWinOcclusion,InterestFeedContentSuggestions,MediaSessionService,HardwareMediaKeyHandling,CertificateTransparencyComponentUpdater");

const t0 = Date.now();
const mark = (m) => console.error(`[PERF] ${m} t=${Date.now() - t0}ms`);

const createWindow = () => {
  const mainWindow = new BrowserWindow({
    width: 800,
    height: 600,
    title: "Identiscan",
    show: false,
    autoHideMenuBar: true,
    webPreferences: { spellcheck: false },
  });
  mark("window-created");
  mainWindow.once("ready-to-show", () => {
    mark("ready-to-show");
    mainWindow.show();
    mark("window-shown");
  });
  mainWindow.webContents.on("did-finish-load", () => mark("did-finish-load"));
  mainWindow.loadFile("./dist/index.html");
};

app.whenReady().then(() => {
  mark("app-ready");
  createWindow();
  app.on("activate", () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow();
  });
});

app.on("window-all-closed", () => {
  if (process.platform !== "darwin") app.quit();
});
