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
// --disable-features=Translate,MediaRouter: no translation/casting here.
app.commandLine.appendSwitch("disable-dev-shm-usage");
app.commandLine.appendSwitch("no-first-run");
app.commandLine.appendSwitch("no-default-browser-check");
app.commandLine.appendSwitch("renderer-process-limit", "1");
app.commandLine.appendSwitch("disable-features", "Translate,MediaRouter");

const createWindow = () => {
  // Create the browser window.
  const mainWindow = new BrowserWindow({
    width: 800,
    height: 600,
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
