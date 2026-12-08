fn main() {
    // Small-device rendering defaults (behavior-preserving; an explicitly
    // set environment always wins so GPU-equipped hosts can opt out):
    // - WEBKIT_DISABLE_DMABUF_RENDERER=1: on GPU-less hosts the dmabuf path
    //   fails over to copies (measured +94 MB idle under Xvfb/lavapipe).
    // - WEBKIT_DISABLE_COMPOSITING_MODE=1: this page is static; skipping
    //   the compositor saves ~16 MB idle plus idle CPU here.
    // Measured headful: 410 -> 316 MB idle, 2.0 -> 1.4% CPU, UI verified
    // identical (typed roll + error toast on screen). JavaScriptCore JIT
    // was also measured (-13 MB) but deliberately left on: the check-in
    // flow runs through it and needs the full E2E to bless the change.
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    if std::env::var_os("WEBKIT_DISABLE_COMPOSITING_MODE").is_none() {
        std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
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
