//! Puts Scovo.exe (and, for the setup, the uninstaller) inside the setup
//! exe, and embeds icon, manifest and version information.
//!
//! SCOVO_EXE: path of the built Scovo.exe. Without it the result is the
//! uninstaller (no payload), which the setup carries in SCOVO_UNINSTALLER.
use std::path::PathBuf;

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for (var, file) in [("SCOVO_EXE", "payload.bin"), ("SCOVO_UNINSTALLER", "uninstaller.bin")] {
        println!("cargo:rerun-if-env-changed={var}");
        let bytes = match std::env::var(var) {
            Ok(p) if !p.is_empty() => {
                println!("cargo:rerun-if-changed={p}");
                std::fs::read(&p).unwrap_or_else(|e| panic!("{var}={p}: {e}"))
            }
            _ => Vec::new(),
        };
        std::fs::write(out.join(file), bytes).unwrap();
    }
    // The version shown and registered is Scovo's own.
    let toml = std::fs::read_to_string("../Cargo.toml").unwrap();
    let version = toml.lines().find_map(|l| l.strip_prefix("version = \"")).and_then(|v| v.split('"').next()).unwrap_or("0.0.0");
    println!("cargo:rustc-env=SCOVO_VERSION={version}");
    println!("cargo:rerun-if-changed=../Cargo.toml");
    println!("cargo:rerun-if-changed=../icons/icon.ico");
    println!("cargo:rerun-if-changed=../app.manifest");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../icons/icon.ico");
        res.set_manifest_file("../app.manifest");
        res.set("ProductName", "Scovo");
        res.set("FileDescription", "Installazione di Scovo");
        res.set("CompanyName", "Kushniriuk D.");
        res.set("LegalCopyright", "© 2026 Kushniriuk D. · MIT");
        res.set("Comments", "Creato da Kushniriuk D.");
        res.set("ProductVersion", version);
        if let Err(e) = res.compile() {
            println!("cargo:warning=icon not embedded: {e}");
        }
    }
}
