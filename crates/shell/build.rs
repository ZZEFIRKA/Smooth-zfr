//! Gives the program its icon, its manifest and what Explorer says about it.
fn main() {
    println!("cargo:rerun-if-changed=res");
    println!("cargo:rerun-if-changed=notes/Notes.cs");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("SmoothNotes.exe");
    if cfg!(windows) {
        let fx = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"Microsoft.NET\Framework64\v4.0.30319");
        let mut compiler = std::process::Command::new(fx.join("csc.exe"));
        compiler.args([
            "/nologo",
            "/target:winexe",
            "/optimize",
            r"/win32icon:res\smooth.ico",
            "/r:System.Xaml.dll",
            "/r:System.Web.Extensions.dll",
            "/r:System.Windows.Forms.dll",
            "/r:System.Drawing.dll",
            "/r:Microsoft.VisualBasic.dll",
        ]);
        for name in ["PresentationFramework.dll", "PresentationCore.dll", "WindowsBase.dll"] {
            compiler.arg(format!("/r:{}", fx.join("WPF").join(name).display()));
        }
        let status = compiler.arg(format!("/out:{}", out.display())).arg(r"notes\Notes.cs").status().expect("Windows .NET Framework 4 compiler");
        assert!(status.success(), "Could not build Smooth Notes");
    } else {
        std::fs::write(out, []).unwrap();
    }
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
