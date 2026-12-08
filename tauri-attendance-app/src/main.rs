fn main() {
    // GPU-less rendering default (behavior-preserving; an explicitly set
    // environment always wins so GPU-equipped hosts can opt out):
    // WEBKIT_DISABLE_DMABUF_RENDERER=1. On hosts without working dmabuf
    // (e.g. Xvfb/lavapipe, MESA DRI3 warnings) the dmabuf path fails over
    // to copies; skipping it saved ~94 MB idle here (410 -> 316 MB in a
    // 20 s-idle back-to-back env comparison, same harness otherwise;
    // official 3x30 s runs: 425 -> ~330 MB, CPU 2.4 -> ~2%). Rendering
    // verified identical (typed roll + error toast on screen). On
    // working-GPU hosts this trades zero-copy for copies - unset it there.
    // Deliberately NOT setting WEBKIT_DISABLE_COMPOSITING_MODE: the
    // in-tree report rejected it, and this kiosk shows a live <video>
    // camera feed that flag was never validated against.
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    tauri::Builder::default()
        // WebKitGTK denies getUserMedia unless the embedder handles the
        // permission-request signal. Without this, `navigator.mediaDevices
        // .getUserMedia({ video })` rejects with NotAllowedError before
        // GStreamer ever opens /dev/video0, and the kiosk shows
        // "Could not access camera. Please check permissions."
        .on_permission_request(|_, kind| match kind {
            tauri::webview::PermissionKind::Camera
            | tauri::webview::PermissionKind::Microphone => {
                tauri::webview::PermissionResponse::Allow
            }
            _ => tauri::webview::PermissionResponse::Default,
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
