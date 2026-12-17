//! File categories used by the filter chips.

pub const OTHER: u8 = 0;
pub const FOLDER: u8 = 1;
pub const PDF: u8 = 2;
pub const DOCUMENT: u8 = 3;
pub const IMAGE: u8 = 4;
pub const VIDEO: u8 = 5;
pub const AUDIO: u8 = 6;
pub const ARCHIVE: u8 = 7;
pub const CODE: u8 = 8;
pub const APP: u8 = 9;
pub const SHEET: u8 = 10;
pub const SLIDES: u8 = 11;
/// Word documents (.doc, .docx, OpenDocument text, RTF).
pub const WORD: u8 = 12;
pub const DAT: u8 = 13;
pub const CSV: u8 = 14;
/// Access databases (.mdb, .accdb).
pub const MDB: u8 = 15;

/// Every filterable category, in the default order of the tiles under the
/// search box (all shown; order and visibility are set in the settings).
pub const ALL: [u8; 15] = [FOLDER, PDF, WORD, SHEET, DAT, CSV, MDB, IMAGE, VIDEO, AUDIO, SLIDES, DOCUMENT, ARCHIVE, CODE, APP];

/// Chip label (Italian source text; translated through `i18n::tr`).
pub fn label(cat: u8) -> &'static str {
    match cat {
        FOLDER => "Cartelle",
        PDF => "PDF",
        DOCUMENT => "Testo",
        WORD => "DOC",
        SHEET => "XLS",
        DAT => "DAT",
        CSV => "CSV",
        MDB => "MDB",
        SLIDES => "Presentazioni",
        IMAGE => "Immagini",
        VIDEO => "Video",
        AUDIO => "Audio",
        ARCHIVE => "Archivi",
        CODE => "Codice",
        APP => "Eseguibili",
        _ => "Altro",
    }
}

const TABLE: &[(u8, &[&str])] = &[
    (PDF, &["pdf"]),
    (WORD, &["doc", "docx", "docm", "dot", "dotx", "odt", "rtf", "pages"]),
    (DAT, &["dat"]),
    (CSV, &["csv", "tsv"]),
    (MDB, &["mdb", "accdb", "mde", "accde", "ldb", "laccdb"]),
    (DOCUMENT, &["txt", "md", "epub", "one", "xps", "tex", "log"]),
    (SHEET, &["xls", "xlsx", "xlsm", "xlsb", "ods", "numbers"]),
    (SLIDES, &["ppt", "pptx", "pptm", "pps", "ppsx", "odp", "key"]),
    (
        IMAGE,
        &[
            "jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "heif", "tif", "tiff", "svg", "ico",
            "raw", "cr2", "cr3", "nef", "arw", "dng", "psd", "ai", "avif", "jfif",
        ],
    ),
    (
        VIDEO,
        &["mp4", "mkv", "mov", "avi", "wmv", "webm", "m4v", "flv", "mpg", "mpeg", "3gp", "ts"],
    ),
    (AUDIO, &["mp3", "wav", "flac", "aac", "ogg", "m4a", "wma", "opus", "aiff", "mid"]),
    (
        ARCHIVE,
        &["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "tgz", "iso", "cab", "zst", "img", "dmg"],
    ),
    (
        CODE,
        &[
            "rs", "js", "jsx", "ts", "tsx", "py", "c", "cpp", "h", "hpp", "cs", "java", "go", "html",
            "css", "scss", "json", "xml", "yml", "yaml", "toml", "sh", "ps1", "sql", "php", "rb",
            "kt", "swift", "vue", "ipynb", "lua", "dart",
        ],
    ),
    (APP, &["exe", "msi", "bat", "cmd", "lnk", "appx", "msix", "appinstaller", "com", "url"]),
];

pub fn of_name(name: &str) -> u8 {
    let ext = match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => &name[i + 1..],
        _ => return OTHER,
    };
    if ext.len() > 12 {
        return OTHER;
    }
    let ext = ext.to_ascii_lowercase();
    // "ts" is ambiguous (video vs TypeScript); the first table hit wins, so
    // TypeScript files are matched by CODE only if not found earlier. Keep
    // video first: .ts video files are more common on typical PCs.
    for (cat, exts) in TABLE {
        if exts.contains(&ext.as_str()) {
            return *cat;
        }
    }
    OTHER
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn categories() {
        assert_eq!(of_name("a.PDF"), PDF);
        assert_eq!(of_name("photo.jpeg"), IMAGE);
        assert_eq!(of_name("backup.tar.gz"), ARCHIVE);
        assert_eq!(of_name(".gitignore"), OTHER);
        assert_eq!(of_name("Makefile"), OTHER);
        assert_eq!(of_name("setup.exe"), APP);
        assert_eq!(of_name("conti.XLSX"), SHEET);
        assert_eq!(of_name("deck.pptx"), SLIDES);
        assert_eq!(of_name("lettera.DOCX"), WORD);
        assert_eq!(of_name("export.csv"), CSV);
        assert_eq!(of_name("archivio.mdb"), MDB);
        assert_eq!(of_name("dati.dat"), DAT);
    }
}
