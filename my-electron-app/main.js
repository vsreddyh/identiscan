// main.js

// Modules to control application life and create native browser window
const { app, BrowserWindow } = require("electron");

// Memory: merge the GPU process into the browser process. This kiosk runs
// under Xvfb with no GPU (SwiftShader software GL), so a separate GPU
// process only buys an extra process plus ~50 MB duplicated overhead.
// Measured: -8.5% idle RSS, 6 -> 5 processes, UI unchanged.
app.commandLine.appendSwitch("in-process-gpu");
// Small-device hardening (behavior-preserving, single-window file:// kiosk):
// --disable-dev-shm-usage: tiny /dev/shm (often 64 MB on small devices)
// crashes Chromium tabs; spill to /tmp instead.
// --no-first-run/--no-default-browser-check: skip first-run tasks.
// --renderer-process-limit=1: one window, one renderer.
// --disable-background-networking/--disable-domain-reliability/
// --disable-component-update/--disable-default-apps/--disable-extensions:
// no prefetch, telemetry, component updater, or apps in a kiosk.
// --disable-gpu-shader-disk-cache: no shader cache writes (flash wear).
// --disable-features: Translate, MediaRouter, AutofillServerCommunication,
// InterestFeedContentSuggestions, MediaSessionService, HardwareMediaKeyHandling,
// CertificateTransparencyComponentUpdater - none used here. (No occlusion
// token: the kiosk runs fullscreen/foreground by design.)
// Measured: same RSS as in-process-gpu alone, ~0.6pp less idle CPU and
// ~2x faster cold spawn (0.24 s vs 0.51 s).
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
app.commandLine.appendSwitch("disable-features", "Translate,MediaRouter,AutofillServerCommunication,InterestFeedContentSuggestions,MediaSessionService,HardwareMediaKeyHandling,CertificateTransparencyComponentUpdater");

const createWindow = () => {
  // Create the browser window.
  const mainWindow = new BrowserWindow({
    width: 800,
    height: 600,
    // No spellcheck dictionaries in the kiosk (roll-number entry only).
    webPreferences: { spellcheck: false },
  });

  // and load the index.html of the app.
  mainWindow.loadFile("./dist/index.html");

  // Open the DevTools.
  // mainWindow.webContents.openDevTools()
};

// This method will be called when Electron has finished
// initialization and is ready to create browser windows.
// Some APIs can only be used after this event occurs.
app.whenReady().then(() => {
  createWindow();

  app.on("activate", () => {
    // On macOS it's common to re-create a window in the app when the
    // dock icon is clicked and there are no other windows open.
    if (BrowserWindow.getAllWindows().length === 0) createWindow();
  });
});

// Quit when all windows are closed, except on macOS. There, it's common
// for applications and their menu bar to stay active until the user quits
// explicitly with Cmd + Q.
app.on("window-all-closed", () => {
  if (process.platform !== "darwin") app.quit();
});

// In this file you can include the rest of your app's specific main process
// code. You can also put them in separate files and require them here.
