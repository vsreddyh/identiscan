// Instrumented COPY of my-electron-app/main.js for windowed perf measurement.
// NOT used by the packaged app. Adds stderr [PERF] timing markers and a fixed
// window title so the harness (tools/measure-windowed.py) can find the window.
// Usage (see tools/PERF_REPORT.md section 5):
//   rm -rf /tmp/opencode/eapp && mkdir -p /tmp/opencode/eapp
//   cp tools/eapp-perf-main.js /tmp/opencode/eapp/main.js
//   cp my-electron-app/package.json /tmp/opencode/eapp/
//   cp -r my-electron-app/dist /tmp/opencode/eapp/dist
//   ln -s $PWD/my-electron-app/node_modules /tmp/opencode/eapp/node_modules
const { app, BrowserWindow } = require("electron");

const t0 = Date.now();
const mark = (m) => console.error(`[PERF] ${m} t=${Date.now() - t0}ms`);

const createWindow = () => {
  const mainWindow = new BrowserWindow({
    width: 800,
    height: 600,
    title: "Identiscan",
    show: false,
    autoHideMenuBar: true,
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
