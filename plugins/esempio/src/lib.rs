//! Plugin di esempio per Scovo.
//!
//! - Legge i sottotitoli `.srt` e `.vtt`: toglie numeri e tempi e lascia solo
//!   le battute, così si possono cercare le frasi di un film.
//! - Aggiunge il comando "Conta parole" al menu dei file.
//!
//! Compilazione:
//! ```text
//! rustup target add wasm32-unknown-unknown
//! cargo build --release --target wasm32-unknown-unknown
//! ```
//! poi copia `target/wasm32-unknown-unknown/release/scovo_plugin_sottotitoli.wasm`
//! nella cartella dei plugin (Impostazioni › Contenuto › Plugin).

/// Il testo restituito resta qui finché Scovo non lo ha letto.
static mut OUT: Vec<u8> = Vec::new();

fn reply(text: String) -> i64 {
    // SAFETY: il plugin gira su un solo thread e Scovo legge il risultato
    // prima della chiamata successiva.
    unsafe {
        let out = &mut *core::ptr::addr_of_mut!(OUT);
        *out = text.into_bytes();
        ((out.as_ptr() as i64) << 32) | out.len() as i64
    }
}

unsafe fn input<'a>(ptr: i32, len: i32) -> &'a [u8] {
    core::slice::from_raw_parts(ptr as usize as *const u8, len as usize)
}

/// Scovo chiede memoria per scriverci il file da leggere.
#[no_mangle]
pub extern "C" fn scovo_alloc(len: i32) -> i32 {
    let mut v = Vec::<u8>::with_capacity(len.max(1) as usize);
    let p = v.as_mut_ptr();
    core::mem::forget(v);
    p as usize as i32
}

#[no_mangle]
pub extern "C" fn scovo_info() -> i64 {
    reply(
        r#"{"name":"Sottotitoli","version":"1.0","extensions":["srt","vtt"],"commands":[{"id":"parole","label":"Conta parole"}]}"#
            .to_string(),
    )
}

#[no_mangle]
pub extern "C" fn scovo_extract(ptr: i32, len: i32) -> i64 {
    let text = String::from_utf8_lossy(unsafe { input(ptr, len) });
    reply(subtitles(&text))
}

#[no_mangle]
pub extern "C" fn scovo_command(id_ptr: i32, id_len: i32, path_ptr: i32, path_len: i32, data_ptr: i32, data_len: i32) -> i64 {
    let id = String::from_utf8_lossy(unsafe { input(id_ptr, id_len) });
    let path = String::from_utf8_lossy(unsafe { input(path_ptr, path_len) });
    let data = String::from_utf8_lossy(unsafe { input(data_ptr, data_len) });
    if id != "parole" {
        return reply(format!("Comando sconosciuto: {id}"));
    }
    let words = data.split_whitespace().count();
    let lines = data.lines().count();
    let chars = data.chars().count();
    let name = path.rsplit(['\\', '/']).next().unwrap_or(&path);
    reply(format!("{name}\n\nParole: {words}\nRighe: {lines}\nCaratteri: {chars}"))
}

/// Solo le battute: niente numeri di sequenza, tempi, intestazioni o tag.
fn subtitles(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let l = line.trim().trim_start_matches('\u{feff}');
        if l.is_empty() || l == "WEBVTT" || l.contains("-->") || l.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let mut clean = String::new();
        let mut in_tag = false;
        for c in l.chars() {
            match c {
                '<' | '{' => in_tag = true,
                '>' | '}' => in_tag = false,
                _ if !in_tag => clean.push(c),
                _ => {}
            }
        }
        out.push_str(clean.trim());
        out.push('\n');
    }
    out
}
