/// Embeds `assets/icon.ico` into the Windows executable (Explorer/taskbar
/// icon). The multi-size `.ico` was generated from `app-logo.png` by the
/// previous Tauri build; if the logo changes, regenerate it and replace
/// the file. Linux uses the PNG via a `.desktop` file at packaging time.
fn main() {
    #[cfg(windows)]
    embed_icon();
}

#[cfg(windows)]
fn embed_icon() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default();
    let icon = std::path::PathBuf::from(manifest).join("../../assets/icon.ico");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(icon.to_str().unwrap_or(""));
    // winresource defaults these from the crate package name
    // (`fasditor-app`); Windows shows FileDescription as the app name in
    // Task Manager, so set the display strings explicitly.
    resource.set("ProductName", "Fasditor");
    resource.set("FileDescription", "Fasditor");
    resource.set("OriginalFilename", "fasditor.exe");
    // A failed embed must fail the build loudly rather than ship the
    // default Rust exe icon.
    if let Err(error) = resource.compile() {
        panic!("could not embed icon.ico: {error}");
    }
}
