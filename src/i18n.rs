//! Translations. Italian text is the key; other languages are lookup
//! tables, so adding a language means adding one table.

use crate::config::Language;
use std::sync::atomic::{AtomicU8, Ordering};

static CURRENT: AtomicU8 = AtomicU8::new(0); // 0 = Italian, 1 = English

pub fn set(lang: Language) {
    let en = match lang {
        Language::It => false,
        Language::En => true,
        Language::Auto => !system_is_italian(),
    };
    CURRENT.store(en as u8, Ordering::Relaxed);
}

pub fn is_english() -> bool {
    CURRENT.load(Ordering::Relaxed) == 1
}

/// Translates an Italian UI string into the current language.
pub fn tr(it: &'static str) -> &'static str {
    if !is_english() {
        return it;
    }
    EN.iter().find(|(k, _)| *k == it).map(|(_, v)| *v).unwrap_or(it)
}

#[cfg(windows)]
fn system_is_italian() -> bool {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    const LANG_ITALIAN: u16 = 0x10;
    (unsafe { GetUserDefaultUILanguage() } & 0x3ff) == LANG_ITALIAN
}

#[cfg(not(windows))]
fn system_is_italian() -> bool {
    std::env::var("LANG").map(|l| l.starts_with("it")).unwrap_or(true)
}

const EN: &[(&str, &str)] = &[
    // chips and groups
    ("Tutto", "All"),
    ("Cartelle", "Folders"),
    ("Documenti", "Documents"),
    ("Testo", "Text"),
    ("Altro", "More"),
    ("Creato da Kushniriuk D.", "Created by Kushniriuk D."),
    ("Adatta", "Fit"),
    ("Nessuna anteprima per questo file", "No preview for this file"),
    ("Doppio clic per aprire", "Double-click to open"),
    ("Ordina", "Sort"),
    ("crescente", "ascending"),
    ("decrescente", "descending"),
    ("Fogli", "Sheets"),
    ("Presentazioni", "Slides"),
    ("Immagini", "Images"),
    ("Archivi", "Archives"),
    ("Codice", "Code"),
    ("Eseguibili", "Programs"),
    ("Altro", "Other"),
    ("File", "Files"),
    // search view
    ("Cerca file e cartelle", "Search files and folders"),
    ("risultati", "results"),
    ("risultato", "result"),
    ("Ordina", "Sort"),
    ("Pertinenza", "Relevance"),
    ("Nome", "Name"),
    ("Data modifica", "Date modified"),
    ("Dimensione", "Size"),
    ("Tipo", "Type"),
    ("Gruppi", "Groups"),
    ("Apri", "Open"),
    ("Cartella", "Folder"),
    ("Mostra nella cartella", "Show in folder"),
    ("Copia percorso", "Copy path"),
    ("Rinomina", "Rename"),
    ("Sposta nel cestino", "Move to Recycle Bin"),
    ("Apri con…", "Open with…"),
    ("Proprietà", "Properties"),
    ("Anteprima", "Preview"),
    ("Filtro", "Filter"),
    ("Chiudi", "Close"),
    ("Indicizzazione…", "Indexing…"),
    ("elementi", "items"),
    ("in tempo reale", "live"),
    ("scansione cartelle", "folder scan"),
    ("Indice istantaneo", "Instant index"),
    ("Riavvia come amministratore: legge la tabella NTFS, indicizza in pochi secondi e si aggiorna in tempo reale",
        "Restart as administrator: reads the NTFS table, indexes in seconds and updates live"),
    ("Sto indicizzando i tuoi file…", "Indexing your files…"),
    ("Puoi già scrivere: i risultati arrivano appena l'indice è pronto", "You can type already: results appear as soon as the index is ready"),
    ("Digita per cercare in tutto il PC", "Type to search your whole PC"),
    ("\"frase esatta\"  ·  foto|video  ·  -escludi  ·  *.pdf  ·  size:>10mb  ·  date:settimana",
        "\"exact phrase\"  ·  photo|video  ·  -exclude  ·  *.pdf  ·  size:>10mb  ·  date:week"),
    ("Nessun risultato", "No results"),
    ("Prova un'altra parola o togli il filtro", "Try another word or remove the filter"),
    ("Nessuna corrispondenza esatta: risultati simili", "No exact match: similar results"),
    ("metadati in caricamento", "loading sizes and dates"),
    // settings
    ("Impostazioni", "Settings"),
    ("Fine", "Done"),
    ("Dove cercare", "Where to search"),
    ("Tutti i dischi del PC (interni e USB)", "All drives on this PC (internal and USB)"),
    ("Aggiungi cartella, disco o percorso di rete (\\\\server\\cartella)", "Add a folder, drive or network path (\\\\server\\share)"),
    ("Aggiungi", "Add"),
    ("Sfoglia…", "Browse…"),
    ("Rimuovi", "Remove"),
    ("istantaneo", "instant"),
    ("scansione", "scan"),
    ("non raggiungibile", "unreachable"),
    ("Escludi", "Exclude"),
    ("Nome di cartella o percorso completo", "Folder name or full path"),
    ("Riscansiona le posizioni non in tempo reale ogni", "Re-scan locations that are not live every"),
    ("minuti (0 = mai)", "minutes (0 = never)"),
    ("Ricostruisci indice ora", "Rebuild index now"),
    ("Ordinamento e gruppi", "Sorting and groups"),
    ("Ordina per", "Sort by"),
    ("Decrescente", "Descending"),
    ("Raggruppa i risultati, in questo ordine:", "Group results, in this order:"),
    ("Filtri", "Filters"),
    ("Scegli quali filtri mostrare e in che ordine. Clic = un filtro, Ctrl+clic = più filtri.",
        "Choose which filters to show and their order. Click = one filter, Ctrl+click = several."),
    ("Aspetto", "Appearance"),
    ("Tema", "Theme"),
    ("Automatico (come Windows)", "Automatic (like Windows)"),
    ("Chiaro", "Light"),
    ("Scuro", "Dark"),
    ("Lingua", "Language"),
    ("Automatica (come Windows)", "Automatic (like Windows)"),
    ("Pannello anteprima", "Preview panel"),
    ("Scorciatoia", "Shortcut"),
    ("Richiama Scovo con", "Open Scovo with"),
    ("Doppio Ctrl", "Double Ctrl"),
    ("Doppio Shift", "Double Shift"),
    ("Doppio Alt", "Double Alt"),
    ("Personalizzata", "Custom"),
    ("Combinazione, es. Ctrl+Shift+F", "Key combination, e.g. Ctrl+Shift+F"),
    ("Combinazione non valida o già in uso", "Invalid combination or already in use"),
    ("Avvio", "Startup"),
    ("Avvia Scovo con Windows", "Start Scovo with Windows"),
    ("Vuoi che Scovo parta all'avvio di Windows?", "Start Scovo when Windows starts?"),
    ("Scovo è su una chiavetta: vuoi che parta all'avvio di Windows quando è inserita?", "Scovo is on a USB stick: start it with Windows when the stick is plugged in?"),
    ("Sì", "Yes"),
    ("No", "No"),
    ("Sintassi di ricerca", "Search syntax"),
    ("Impostazioni salvate in", "Settings saved in"),
    ("Apri Scovo", "Open Scovo"),
    ("Informazioni", "About"),
    ("Creato da Kushniriuk D.", "Created by Kushniriuk D."),
    ("Gratuito e open source, licenza MIT. Nessuna telemetria: tutto resta sul tuo PC.", "Free and open source, MIT license. No telemetry: everything stays on your PC."),
    ("Percorso copiato", "Path copied"),
    ("Creato", "Created"),
    ("Nel contenuto", "Inside files"),
    ("Contenuto dei file", "File contents"),
    ("Cerca anche dentro i file (testo, codice, PDF, Word, Excel, PowerPoint, OpenDocument, ZIP, 7z, e-mail eml/msg/pst)", "Also search inside files (text, code, PDF, Word, Excel, PowerPoint, OpenDocument, ZIP, 7z, e-mail eml/msg/pst)"),
    ("Cartella in cui leggere i file", "Folder whose files are read"),
    ("Salta i file più grandi di", "Skip files larger than"),
    ("· dimensione massima dell'indice", "· maximum index size"),
    ("documenti", "documents"),
    ("lettura in corso", "reading"),
    ("documenti nell'indice", "documents in the index"),
    ("Svuota", "Clear"),
    ("contenuti", "contents"),
    ("Controlla se ci sono nuove versioni (l'installazione chiede sempre conferma)", "Check for new versions (installing always asks first)"),
    ("Segnala un problema", "Report a problem"),
    ("è disponibile", "is available"),
    ("Più tardi", "Later"),
    ("Installa", "Install"),
    ("Novità", "What's new"),
    ("Download in corso…", "Downloading…"),
    ("Aggiornamento annullato: il file scaricato non corrisponde", "Update cancelled: the downloaded file does not match"),
    ("Aggiornamento non riuscito: riprova o scaricalo da GitHub", "Update failed: try again or download it from GitHub"),
    ("Apri il log degli errori", "Open error log"),
    ("Nessun errore registrato", "No errors logged"),
    ("Spazio o Esc per chiudere", "Space or Esc to close"),
    ("Cerca anche per significato (IA locale, funziona senza internet)", "Also search by meaning (local AI, works offline)"),
    ("Serve un modello da scaricare una volta sola", "Needs a model, downloaded once"),
    ("Scarica il modello", "Download the model"),
    ("Annulla", "Cancel"),
    ("analisi in corso", "analysing"),
    ("documenti analizzati", "documents analysed"),
    ("Rimuovi il modello", "Remove the model"),
    ("Errore", "Error"),
    ("Riprova", "Retry"),
    ("Per significato", "By meaning"),
    ("Leggi anche il testo nelle immagini e nei PDF scansionati (OCR, più lento)", "Also read text in images and scanned PDFs (OCR, slower)"),
    ("Nessuna lingua OCR installata: aggiungila in Impostazioni di Windows → Lingua", "No OCR language installed: add one in Windows Settings → Language"),
    ("Spostato nel cestino", "Moved to Recycle Bin"),
    ("File copiato: incollalo dove vuoi", "File copied: paste it anywhere"),
    ("File tagliato: incollalo nella cartella di destinazione", "File cut: paste it in the destination folder"),
    ("Impossibile usare gli appunti", "Could not use the clipboard"),
    ("Sposta in…", "Move to…"),
    ("Copia in…", "Copy to…"),
    ("Spostato in", "Moved to"),
    ("Copiato in", "Copied to"),
    ("Operazione non riuscita", "Operation failed"),
    ("Copia file", "Copy file"),
    ("Inclusi nomi simili (errori di battitura)", "Similar names included (typos)"),
    ("Ricerca salvata", "Search saved"),
    ("Ricerca rimossa dalle salvate", "Search removed from saved"),
    ("Salva questa ricerca (Ctrl+S)", "Save this search (Ctrl+S)"),
    ("Risultato copiato:", "Result copied:"),
    ("Invio o clic per copiare il risultato", "Enter or click to copy the result"),
    ("Comando di Windows: clic per aprire", "Windows command: click to open"),
    ("Ricerche salvate", "Saved searches"),
    ("Ricerche recenti", "Recent searches"),
    ("Rimuovi dalle salvate", "Remove from saved"),
    ("Cancella", "Clear"),
    ("Gruppo", "Group"),
    ("Elimina", "Delete"),
    ("Indice di questo PC:", "Index of this PC:"),
    ("Indice di", "Index of"),
    ("in pausa: PC a batteria", "paused: on battery"),
    ("in pausa: PC occupato", "paused: PC busy"),
    ("In pausa quando il PC va a batteria", "Pause while on battery"),
    ("In pausa quando il PC è occupato (CPU oltre il 70%)", "Pause while the PC is busy (CPU above 70%)"),
    ("elementi", "items"),
    ("Compressione di", "Compressing"),
    ("Creato", "Created"),
    ("Impossibile creare lo ZIP", "Could not create the ZIP"),
    ("aggiunto ai preferiti", "added to favourites"),
    ("tolto dai preferiti", "removed from favourites"),
    ("Comprimi in ZIP", "Compress to ZIP"),
    ("Aggiungi ai preferiti", "Add to favourites"),
    ("Togli dai preferiti", "Remove from favourites"),
    ("Etichette…", "Labels…"),
    ("Etichette", "Labels"),
    ("preferiti", "favourites"),
    ("Preferiti", "Favourites"),
    ("Mostra tutti", "Show all"),
    ("Nuova etichetta, poi Invio", "New label, then Enter"),
    ("Cerca con tag:nome", "Search with tag:name"),
    ("Fatto", "Done"),
    ("selezionati", "selected"),
    ("tasto destro per le azioni", "right-click for actions"),
    ("Strumento di Scovo: clic per avviare", "Scovo tool: click to start"),
    ("Archivio", "Archive"),
    ("copie identiche", "identical copies"),
    ("recuperabili", "to free"),
    ("gruppi,", "groups,"),
    (" (parziale: restringi la ricerca)", " (partial: narrow the search)"),
    ("estensione", "extension"),
    ("categoria", "category"),
    ("dimensione", "size"),
    ("data di modifica", "date modified"),
    ("nel percorso", "in the path"),
    ("solo cartelle", "folders only"),
    ("solo file", "files only"),
    ("espressione regolare", "regular expression"),
    ("Taglia file", "Cut file"),
    ("Riavvia come amministratore", "Restart as administrator"),
    ("Esci", "Quit"),
    ("Impossibile salvare le impostazioni", "Could not save settings"),
    ("Impossibile rinominare", "Could not rename"),
    ("Impossibile spostare nel cestino", "Could not move to Recycle Bin"),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translates_and_falls_back() {
        set(Language::En);
        assert_eq!(tr("Cartelle"), "Folders");
        assert_eq!(tr("non tradotto"), "non tradotto");
        set(Language::It);
        assert_eq!(tr("Cartelle"), "Cartelle");
    }
}
