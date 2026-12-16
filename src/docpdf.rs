//! Word, Excel, PowerPoint, OpenDocument and RTF files previewed as real
//! pages, like PDFs: the document is turned into a PDF by the office suite
//! installed on the PC (Microsoft Office through its automation interface,
//! else LibreOffice in headless mode), once, and the PDF is kept in
//! Scovo-data\pdf so the next preview is instant.
//!
//! Macros never run: Office is told to disable them before opening the
//! file (AutomationSecurity = force disable), documents open read-only,
//! and a dummy password makes protected files fail instead of asking.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(true);

/// From the settings (Impostazioni › Aspetto › Anteprima).
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// File types turned into pages.
pub const EXTS: &[&str] = &["doc", "docx", "docm", "dot", "dotx", "rtf", "odt", "xls", "xlsx", "xlsm", "xlsb", "ods", "ppt", "pptx", "pptm", "pps", "ppsx", "odp", "vsd", "vsdx"];

fn cache_dir() -> PathBuf {
    crate::config::Config::data_dir().join("pdf")
}

/// Where the converted PDF of this version of the file is kept.
fn cached_pdf(src: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(src).ok()?;
    let mtime = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let key = format!("{}|{}|{}", src.to_string_lossy().to_lowercase(), meta.len(), mtime);
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    Some(cache_dir().join(format!("{h:016x}.pdf")))
}

/// The PDF already made for this file, if any (fast: no conversion).
pub fn ready(src: &Path) -> Option<PathBuf> {
    cached_pdf(src).filter(|p| p.is_file())
}

/// Converts the file now (seconds: the office program has to start).
/// None if no office suite can open it.
pub fn convert(src: &Path) -> Option<PathBuf> {
    let out = cached_pdf(src)?;
    if out.is_file() {
        return Some(out);
    }
    std::fs::create_dir_all(cache_dir()).ok()?;
    prune();
    let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let tmp = out.with_extension("tmp.pdf");
    let _ = std::fs::remove_file(&tmp);
    let ok = office::convert(src, &tmp, &ext) || libreoffice(src, &tmp);
    if ok && tmp.is_file() && std::fs::rename(&tmp, &out).is_ok() {
        return Some(out);
    }
    let _ = std::fs::remove_file(&tmp);
    None
}

/// Keeps the cache under 300 MB, oldest out first.
fn prune() {
    let Ok(rd) = std::fs::read_dir(cache_dir()) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, p) in files {
        if total < 300 << 20 {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= len;
        }
    }
}

/// LibreOffice: `soffice --headless --convert-to pdf`.
fn libreoffice(src: &Path, dst: &Path) -> bool {
    let candidates: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .map(|d| Path::new(&d).join("LibreOffice").join("program").join("soffice.exe"))
        .chain(std::iter::once(PathBuf::from("/usr/bin/soffice")))
        .collect();
    let Some(exe) = candidates.into_iter().find(|p| p.is_file()) else { return false };
    let Some(outdir) = dst.parent() else { return false };
    // A private profile: works even while the user has LibreOffice open.
    let profile = cache_dir().join("lo-profile");
    let profile_url = format!("file:///{}", profile.to_string_lossy().replace('\\', "/").trim_start_matches('/'));
    let work = outdir.join(format!("lo-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&work);
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(format!("-env:UserInstallation={profile_url}")).args(["--headless", "--norestore", "--convert-to", "pdf", "--outdir"]).arg(&work).arg(src);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let ok = run_with_timeout(cmd, 90);
    let made = src.file_stem().map(|s| work.join(format!("{}.pdf", s.to_string_lossy())));
    let moved = ok && made.is_some_and(|m| std::fs::rename(m, dst).is_ok());
    let _ = std::fs::remove_dir_all(&work);
    moved
}

fn run_with_timeout(mut cmd: std::process::Command, secs: u64) -> bool {
    let Ok(mut child) = cmd.spawn() else { return false };
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if start.elapsed().as_secs() < secs => std::thread::sleep(std::time::Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                return false;
            }
        }
    }
}

#[cfg(windows)]
mod office {
    //! Microsoft Office through COM automation (IDispatch, late bound).
    use std::path::Path;
    use windows::core::{BSTR, GUID, HSTRING, PCWSTR};
    use windows::Win32::System::Com::{CLSIDFromProgID, CoCreateInstance, IDispatch, CLSCTX_LOCAL_SERVER, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT, DISPPARAMS};
    use windows::Win32::System::Ole::DISPID_PROPERTYPUT;
    use windows::Win32::System::Variant::VARIANT;

    const LOCALE_USER_DEFAULT: u32 = 0x0400;
    /// msoAutomationSecurityForceDisable: no macros at all.
    const FORCE_DISABLE: i32 = 3;

    fn dispid(obj: &IDispatch, name: &str) -> Option<i32> {
        let wide = HSTRING::from(name);
        let names = [PCWSTR(wide.as_ptr())];
        let mut id = 0i32;
        unsafe { obj.GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, LOCALE_USER_DEFAULT, &mut id).ok()? };
        Some(id)
    }

    /// Calls a method or property. `args` in natural order.
    fn call(obj: &IDispatch, name: &str, flags: DISPATCH_FLAGS, args: &[VARIANT]) -> Option<VARIANT> {
        let id = dispid(obj, name)?;
        // IDispatch takes the arguments last to first.
        let mut rev: Vec<VARIANT> = args.iter().rev().cloned().collect();
        let mut named = DISPID_PROPERTYPUT;
        let params = DISPPARAMS {
            rgvarg: rev.as_mut_ptr(),
            rgdispidNamedArgs: if flags == DISPATCH_PROPERTYPUT { &mut named } else { std::ptr::null_mut() },
            cArgs: rev.len() as u32,
            cNamedArgs: if flags == DISPATCH_PROPERTYPUT { 1 } else { 0 },
        };
        let mut result = VARIANT::default();
        unsafe { obj.Invoke(id, &GUID::zeroed(), LOCALE_USER_DEFAULT, flags, &params, Some(&mut result), None, None).ok()? };
        Some(result)
    }

    fn get(obj: &IDispatch, name: &str) -> Option<IDispatch> {
        let v = call(obj, name, DISPATCH_PROPERTYGET, &[])?;
        IDispatch::try_from(&v).ok()
    }

    fn put(obj: &IDispatch, name: &str, value: VARIANT) -> bool {
        call(obj, name, DISPATCH_PROPERTYPUT, &[value]).is_some()
    }

    fn method(obj: &IDispatch, name: &str, args: &[VARIANT]) -> Option<VARIANT> {
        call(obj, name, DISPATCH_METHOD, args)
    }

    fn start(progid: &str) -> Option<IDispatch> {
        unsafe {
            let clsid = CLSIDFromProgID(&HSTRING::from(progid)).ok()?;
            CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER).ok()
        }
    }

    fn s(v: &Path) -> VARIANT {
        VARIANT::from(BSTR::from(v.to_string_lossy().as_ref()))
    }

    pub fn convert(src: &Path, dst: &Path, ext: &str) -> bool {
        let r = match ext {
            "doc" | "docx" | "docm" | "dot" | "dotx" | "rtf" | "odt" => word(src, dst),
            "xls" | "xlsx" | "xlsm" | "xlsb" | "ods" => excel(src, dst),
            "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "odp" => powerpoint(src, dst),
            "vsd" | "vsdx" => visio(src, dst),
            _ => None,
        };
        r.is_some() && dst.is_file()
    }

    fn word(src: &Path, dst: &Path) -> Option<()> {
        let app = start("Word.Application")?;
        let _ = put(&app, "Visible", VARIANT::from(false));
        let _ = put(&app, "DisplayAlerts", VARIANT::from(0i32));
        let _ = put(&app, "AutomationSecurity", VARIANT::from(FORCE_DISABLE));
        let r = (|| {
            let docs = get(&app, "Documents")?;
            // Open(FileName, ConfirmConversions, ReadOnly, AddToRecentFiles, PasswordDocument)
            let d = method(&docs, "Open", &[s(src), VARIANT::from(false), VARIANT::from(true), VARIANT::from(false), VARIANT::from(BSTR::from("scovo-no-password"))])?;
            let doc = IDispatch::try_from(&d).ok()?;
            // ExportAsFixedFormat(OutputFileName, ExportFormat = wdExportFormatPDF)
            let ok = method(&doc, "ExportAsFixedFormat", &[s(dst), VARIANT::from(17i32)]);
            let _ = method(&doc, "Close", &[VARIANT::from(0i32)]);
            ok.map(|_| ())
        })();
        let _ = method(&app, "Quit", &[VARIANT::from(0i32)]);
        r
    }

    fn excel(src: &Path, dst: &Path) -> Option<()> {
        let app = start("Excel.Application")?;
        let _ = put(&app, "Visible", VARIANT::from(false));
        let _ = put(&app, "DisplayAlerts", VARIANT::from(false));
        let _ = put(&app, "AutomationSecurity", VARIANT::from(FORCE_DISABLE));
        let r = (|| {
            let books = get(&app, "Workbooks")?;
            // Open(Filename, UpdateLinks, ReadOnly, Format, Password)
            let b = method(&books, "Open", &[s(src), VARIANT::from(0i32), VARIANT::from(true), VARIANT::from(5i32), VARIANT::from(BSTR::from("scovo-no-password"))])?;
            let book = IDispatch::try_from(&b).ok()?;
            // ExportAsFixedFormat(Type = xlTypePDF, Filename)
            let ok = method(&book, "ExportAsFixedFormat", &[VARIANT::from(0i32), s(dst)]);
            let _ = method(&book, "Close", &[VARIANT::from(false)]);
            ok.map(|_| ())
        })();
        let _ = method(&app, "Quit", &[]);
        r
    }

    fn powerpoint(src: &Path, dst: &Path) -> Option<()> {
        let app = start("PowerPoint.Application")?;
        let _ = put(&app, "AutomationSecurity", VARIANT::from(FORCE_DISABLE));
        let r = (|| {
            let pres = get(&app, "Presentations")?;
            // Open(FileName, ReadOnly = msoTrue, Untitled = msoFalse, WithWindow = msoFalse)
            let p = method(&pres, "Open", &[s(src), VARIANT::from(-1i32), VARIANT::from(0i32), VARIANT::from(0i32)])?;
            let doc = IDispatch::try_from(&p).ok()?;
            // SaveAs(FileName, ppSaveAsPDF)
            let ok = method(&doc, "SaveAs", &[s(dst), VARIANT::from(32i32)]);
            let _ = method(&doc, "Close", &[]);
            ok.map(|_| ())
        })();
        // Only quit if no other presentation is open (the user's own work).
        let open = get(&app, "Presentations").and_then(|p| call(&p, "Count", DISPATCH_PROPERTYGET, &[])).and_then(|v| i32::try_from(&v).ok()).unwrap_or(0);
        if open == 0 {
            let _ = method(&app, "Quit", &[]);
        }
        r
    }

    fn visio(src: &Path, dst: &Path) -> Option<()> {
        let app = start("Visio.InvisibleApp")?;
        let _ = put(&app, "AlertResponse", VARIANT::from(7i32));
        let r = (|| {
            let docs = get(&app, "Documents")?;
            // OpenEx(FileName, visOpenRO | visOpenDontList | visOpenMacrosDisabled)
            let d = method(&docs, "OpenEx", &[s(src), VARIANT::from(2i32 | 8 | 128)])?;
            let doc = IDispatch::try_from(&d).ok()?;
            // ExportAsFixedFormat(FixedFormat = visFixedFormatPDF, OutputFileName, Intent, PrintRange)
            let ok = method(&doc, "ExportAsFixedFormat", &[VARIANT::from(1i32), s(dst), VARIANT::from(0i32), VARIANT::from(0i32)]);
            let _ = method(&doc, "Close", &[]);
            ok.map(|_| ())
        })();
        let _ = method(&app, "Quit", &[]);
        r
    }
}

#[cfg(not(windows))]
mod office {
    pub fn convert(_: &std::path::Path, _: &std::path::Path, _: &str) -> bool {
        false
    }
}
