fn main() {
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
