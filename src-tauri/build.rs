fn main() {
    #[cfg(target_os = "macos")]
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "authorization_status",
            "retry_authorization",
            "cleaner_home",
            "scan_cleaner",
            "preview_cleaner",
            "execute_cleaner",
            "quit",
        ]),
    ))
    .expect("failed to prepare the desktop host");
}
