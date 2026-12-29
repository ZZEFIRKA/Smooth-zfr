//! Gives the program its icon, its manifest and what Explorer says about it.
fn main() {
    // No executable artifacts for non-Windows or non-x64 targets. Keep the
    // portable core independent; this gate belongs to the shell binary.
    assert!(std::env::var("CARGO_CFG_TARGET_OS").ok().as_deref()==Some("windows")&&
        std::env::var("CARGO_CFG_TARGET_ARCH").ok().as_deref()==Some("x86_64"),
        "Smooth-zfr shell artifacts require Windows x64 targets.");
    println!("cargo:rerun-if-changed=res");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("res/smooth.ico")
        .set_manifest_file("res/smooth.manifest")
        .set("ProductName", "Smooth-zfr")
        // Windows uses FileDescription as the friendly process name. Keep the actual
        // executable name stable for the installer, command line and updater.
        .set("FileDescription", "Smooth-zfr")
        .set("OriginalFilename", "smooth.exe")
        .set("LegalCopyright", "Smooth contributors, GPL-3.0");
    if let Err(e) = r.compile() {
        // The program works without it, for those who build without the resource compiler.
        println!("cargo:warning=no icon: {e}");
    }
}
