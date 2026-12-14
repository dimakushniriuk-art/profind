//! Embeds the application icon into the Windows executable.
fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=app.manifest");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/icon.ico");
        res.set_manifest_file("app.manifest");
        res.set("ProductName", "ProFind");
        res.set("FileDescription", "ProFind");
        res.set("CompanyName", "Kushniriuk D.");
        res.set("LegalCopyright", "© 2026 Kushniriuk D. · MIT");
        res.set("Comments", "Creato da Kushniriuk D.");
        if let Err(e) = res.compile() {
            println!("cargo:warning=icon not embedded: {e}");
        }
    }
}
