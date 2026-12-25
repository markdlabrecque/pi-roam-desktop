fn main() {
    // Naming the commands here puts each behind a permission, which only the
    // capability for the app's own screen grants.
    let commands = &["status", "retry", "set_address", "hold", "back"];
    let manifest = tauri_build::AppManifest::new().commands(commands);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("failed to build the Tauri app");
}
