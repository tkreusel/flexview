//! Puts the app icon into the Windows exe (Explorer, taskbar, Alt+Tab).

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon/flexview.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon/flexview.ico");
        res.set("ProductName", "flexview");
        res.set("FileDescription", "flexview molecular viewer");
        res.set("LegalCopyright", "Copyright (c) 2026 Tobias Kreusel");
        if let Err(e) = res.compile() {
            // A missing resource compiler must not stop the build; the exe just has no icon.
            println!("cargo:warning=could not embed the icon: {e}");
        }
    }
}
