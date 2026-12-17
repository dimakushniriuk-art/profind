# Scovo: documentazione tecnica

Questo documento spiega come è fatto Scovo dentro: architettura, moduli, indice, ricerca, sicurezza, build e rilasci. Per l'uso dell'app c'è il [manuale utente (PDF)](Manuale-Scovo.pdf).

Riferito alla versione **1.3.1** (dicembre 2026). Le novità di ogni versione sono in [CHANGELOG.md](../CHANGELOG.md).

## 1. In breve

| | |
|---|---|
| Linguaggio | Solo Rust (edition 2021, `rust-version = 1.85`). Nessun altro linguaggio nel codice dell'app: niente HTML/CSS/JS, niente webview, niente C# o Python. |
| Interfaccia | `eframe`/`egui` 0.38 con backend OpenGL (`glow`), finestra senza bordi e trasparente, con barra del titolo disegnata da Scovo; vetro di Windows tramite `window-vibrancy` (di default "Vetro trasparente", in alternativa Acrylic o Mica). |
| Piattaforma | Windows 10 22H2 e Windows 11, x64 e ARM64. Su Linux compila solo per sviluppare l'interfaccia. |
| Distribuzione | Installer guidato `Scovo-Setup-x64/arm64.exe` (installazione per utente, senza amministratore), versione portatile in zip, exe singolo `Scovo-x64/arm64.exe`. |
| Dimensione del codice | circa 25.000 righe in 58 moduli (`src/`), più l'installer (`installer/`, circa 1.100 righe); 102 unit test. |
| Licenza | MIT, © 2026 Kushniriuk D. |

## 2. Architettura

```
          ┌──────────────────────────── processo Scovo (utente normale) ───────────────────────────┐
          │                                                                                        │
 tastiera │  platform.rs ── doppio Ctrl (hook WH_KEYBOARD_LL) / os_ui.rs ── tasto personalizzato,  │
 ────────►│                 icona nell'area di notifica                                            │
          │        │                                                                               │
          │        ▼                                                                               │
          │  app.rs (egui) ── interfaccia: ricerca, risultati, anteprima, impostazioni, finestre   │
          │        │  search()                       ▲ Status / Results                            │
          │        ▼                                 │                                             │
          │  engine.rs ── possiede Config, Index (RwLock), indice dei contenuti, IA locale         │
          │     │            │               │                │                                    │
          │     ▼            ▼               ▼                ▼                                    │
          │  index.rs     search.rs       content.rs       semantic.rs / vision.rs                 │
          │  (nomi in     (rayon, ordina,  (Tantivy, BM25)  (candle, vettori)                       │
          │   memoria)     raggruppa)          ▲                                                   │
          │     ▲                              │ extract.rs, markup.rs, metadata.rs, ocr.rs,       │
          │     │                              │ plugins.rs (wasmi)                                │
          │  scanner:  walk.rs (cartelle) · notify (exFAT/FAT, rete) · elevate.rs (client NTFS)    │
          └─────┼──────────────────────────────────────────────────────────────────────────────────┘
                │ named pipe \\.\pipe\scovo-index-…  (solo l'utente e il processo della finestra)
          ┌─────▼──────────── scovo.exe --indexer (elevato, via attività pianificata) ─────────────┐
          │  mft.rs ── legge la MFT con FSCTL_ENUM_USN_DATA e segue il journal USN                 │
          └────────────────────────────────────────────────────────────────────────────────────────┘
```

Un solo eseguibile, che a seconda degli argomenti fa cose diverse (`main.rs`):

| Argomento | Cosa fa |
|---|---|
| nessuno | apre la finestra (una sola istanza per utente: mutex `Local\Scovo.SingleInstance`; una seconda copia porta in primo piano la prima) |
| `--background` | parte nascosto (avvio con Windows) |
| `--indexer <pipe>` | aiutante elevato che legge i dischi NTFS (vedi 4.2) |
| `--in <cartella>` | "Cerca con Scovo qui" da Esplora file |
| `file.scovo` | importa un elenco di cartelle di ricerca |
| `--self-test` | prova senza finestra di indice, ricerca, estrazione testo, immagini; codice di uscita 0 = tutto a posto (usato dalla CI) |
| `--unregister` | toglie da Windows quello che Scovo ha aggiunto (usato dalla disinstallazione) |
| `--updated`, `--rolled-back` | riavvio dopo un aggiornamento o dopo il ritorno alla versione precedente |
| `--bench [--everything DIR]` | misura velocità di lettura e di ricerca, e le confronta con voidtools Everything |

### Thread

- **Thread dell'interfaccia** (egui): disegna e risponde ai tasti. Non legge mai dischi: chiede i dati all'engine o a thread di lavoro e ridisegna quando sono pronti.
- **Scansione**: un thread per radice (disco o cartella), in parallelo con `rayon`.
- **Monitor**: un thread per volume NTFS che segue il journal USN; `notify` per i dischi senza journal.
- **Timer** (`spawn_rescan_timer`, ogni 30 s): ricerche sorvegliate, nuove foto per la ricerca nelle immagini (ogni 20 min), controllo dell'indice (3 min dopo l'avvio, poi ogni 6 ore), riscansione delle posizioni non in tempo reale, salvataggio dell'indice.
- **Contenuto, IA, anteprime, miniature, icone**: thread in background a bassa priorità.

## 3. Moduli

| Area | Moduli |
|---|---|
| Avvio e sistema | `main.rs`, `platform.rs` (doppio Ctrl, primo piano, posizione e dimensione della finestra in un thread a parte, apertura file, notifiche, appunti), `os_ui.rs` (tasto personalizzato, icona di notifica), `elevate.rs`, `explorer.rs` (menu di Esplora file), `update.rs`, `log.rs` (log, segnalazione dei crash), `setup.rs` |
| Interfaccia | `app.rs`, `theme.rs` (colori, font, accento), `i18n.rs` (italiano/inglese), `icons.rs` (icone di Windows), `thumbs.rs` |
| Indice dei nomi | `index.rs`, `mft.rs`, `walk.rs`, `offline.rs` (dischi scollegati), `cloud.rs`, `health.rs`, `engine.rs` |
| Ricerca | `query.rs` (sintassi), `natural.rs` (linguaggio naturale), `search.rs`, `assist.rs` (suggerimenti, calcolatrice, comandi), `category.rs`, `recent.rs`, `choices.rs`, `quality.rs` |
| Contenuto | `content.rs`, `extract.rs`, `markup.rs`, `metadata.rs`, `ocr.rs`, `throttle.rs`, `plugins.rs` |
| IA locale | `semantic.rs` (testi), `vision.rs` (foto), `summary.rs` (riassunto senza modello) |
| Anteprima | `preview.rs`, `rich.rs` (codice, Markdown, tabelle, SVG, font, 3D, confronto), `player.rs` (audio/video), `docpdf.rs` (Office e OpenDocument impaginati), `cad.rs` (DXF e DWG) |
| Azioni sui file | `undo.rs`, `bulkrename.rs`, `shred.rs`, `dupes.rs`, `cleanup.rs`, `rules.rs` |
| Organizzazione | `tags.rs`, `collections.rs`, `watched.rs`, `together.rs`, `folders.rs` (file `.scovo`) |
| Sicurezza | `private.rs`, `guard.rs` |
| Qualità | `bench.rs`, `quality.rs` |

## 4. Indice dei nomi

### 4.1 Struttura in memoria (`index.rs`)

Ogni file o cartella è una `Entry` compatta:

```rust
pub struct Entry {
    name_off: u32, lower_off: u32,   // posizione del nome e della sua copia minuscola
    name_len: u16, lower_len: u16,   //   in un unico buffer di byte condiviso
    pub parent: u32,                 // indice della cartella che la contiene
    pub root: u8, pub cat: u8,       // radice (disco/cartella) e categoria (PDF, immagini…)
    flags: u8,                       // cartella, cancellata
}
```

- I nomi sono salvati una volta sola; il percorso completo si ricostruisce risalendo i `parent`. Dimensione e data stanno in un vettore `Meta` separato, così il ciclo di ricerca tocca meno memoria.
- Circa 90 byte per file in memoria (1 milione di file ≈ 90 MB).
- Le cancellazioni segnano l'elemento come cancellato; quando sono troppe l'indice viene ricostruito.

### 4.2 Come si riempie

1. **NTFS, via veloce** (`mft.rs`): enumerazione della Master File Table con `FSCTL_ENUM_USN_DATA` (lo stesso metodo di Everything), poi `FSCTL_READ_USN_JOURNAL` per gli aggiornamenti in tempo reale. Nessuna cartella viene aperta: milioni di elementi in pochi secondi. Dimensioni e date si caricano dopo, in background, a fette.
2. **Altri dischi** (`walk.rs`): scansione parallela delle cartelle. Per exFAT/FAT e cartelle di rete il crate `notify` segnala le modifiche: dopo 2 secondi di calma quel disco viene riletto.
3. **Posizioni non seguibili** (NAS, condivisioni): riscansione a intervalli (`rescan_minutes`, 30 di default).
4. **Dischi scollegati** (`offline.rs`): l'elenco dei file di dischi USB e cartelle di rete viene salvato; quando non ci sono, i loro file restano cercabili e segnati "scollegato".

### 4.3 L'aiutante elevato (`elevate.rs`)

Aprire un volume (`\\.\C:`) richiede i permessi di amministratore. Per non far girare tutta l'app come amministratore:

- la finestra gira come utente normale (`app.manifest`: `asInvoker`), così il trascinamento verso Esplora file funziona (UIPI blocca il drag da un processo elevato);
- una seconda copia, `scovo.exe --indexer`, gira elevata, legge i volumi e invia i record alla finestra su una **named pipe**;
- la prima volta Windows mostra un solo prompt UAC; poi Scovo registra un'**attività pianificata** "con i privilegi più elevati" che Windows avvia senza chiedere. Se l'exe cambia cartella o lettera di unità, il prompt torna una volta;
- la pipe ha un descrittore di sicurezza `D:P(A;;GA;;;<SID dell'utente>)` con livello di integrità, rifiuta i client remoti (`PIPE_REJECT_REMOTE_CLIENTS`) e verifica con `GetNamedPipeClientProcessId` che il client sia il processo della finestra. L'aiutante si chiude con la finestra;
- protocollo binario semplice: messaggi `RECORDS`, `END`, `CHANGES` e risposte `OK` / `DENIED` / `FAILED`;
- se l'utente rifiuta l'UAC, Scovo usa la scansione delle cartelle e non chiede più finché non si preme "Indice istantaneo".

### 4.4 Salvataggio e controllo

- L'indice viene salvato in `Scovo-data/pc/<NOME-PC>/index.bin`, compresso con LZ4 (`lz4_flex`, circa 40 byte per file), con una chiave che identifica le impostazioni (dischi, cartelle, esclusioni) e un codice di controllo. Al riavvio la ricerca è pronta subito (0,15 s per C: nel benchmark) mentre la scansione completa prosegue.
- `health.rs`: controlla un campione di 400 file sul disco. Se più del 10% non esiste più, o l'indice è pieno di voci cancellate, lo ricostruisce da solo. Un file salvato rovinato viene scartato.

## 5. Ricerca

### 5.1 Dalla frase alla query

1. `natural.rs` riscrive le frasi in linguaggio naturale nella sintassi dei filtri (`pdf di marzo sulle fatture` → `type:pdf date:2026-03 ~fatture`), in italiano e inglese. La riscrittura è mostrata sotto la barra.
2. `query.rs` interpreta la sintassi: parole (AND), `"frase"`, `|`/`OR`, `-`/`NOT`, jolly `*` `?`, `/regex/` e `regex:`, filtri `ext:` `type:` `size:` `date:` `path:` `in:` `folder:` `file:` `tag:` `fav:` `raccolta:` `recenti:` `big:` `dupe:` `simili:` `foto:` `autore:` `titolo:` `fotocamera:` `gps:` `durata:`.
3. `assist.rs` aggiunge suggerimenti, ricerche salvate e recenti, calcolatrice e comandi di Windows.

### 5.2 Esecuzione (`search.rs`)

- Ricerca parallela con `rayon` su blocchi dell'indice; confronto sui nomi minuscoli con `memchr`.
- Se le corrispondenze esatte sono meno di una soglia, si aggiungono quelle con un errore di battitura. Un prefiltro scarta subito i nomi che non possono corrispondere (una parola inesistente su 3 milioni di file: da 257 a 54 ms).
- Ordinamento: pertinenza, nome, data, dimensione, tipo; raggruppamento cartelle → file → immagini (ordine configurabile).
- La pertinenza unisce: posizione della parola nel nome, file aperti spesso e di recente ("frecency", `recent.rs`), file scelti dopo la stessa ricerca (`choices.rs`), punteggio del contenuto. Senza gruppi, nomi e contenuto stanno in una classifica unica e ogni risultato dice perché è in lista.
- Le cartelle private (`private.rs`) vengono tolte dai risultati finché sono bloccate.

### 5.3 Indice dei contenuti (`content.rs`)

- Motore **Tantivy** 0.27 (BM25, stemming), salvato in `Scovo-data/pc/<PC>/content`. Campi: `path`, `body`, `mtime`, `people`, `title`, `camera`, `duration`, `gps`.
- Aggiornamento incrementale: si rilegge solo ciò che è nuovo o cambiato.
- Estrazione del testo (`extract.rs`, `markup.rs`), tutta in Rust: testo e codice, PDF (`pdf-extract`, `lopdf`), Office Open XML e OpenDocument (`zip` + `quick-xml`), EPUB, HTML, RTF, Markdown, ZIP e 7z (`sevenz-rust2`), e-mail `.eml` (`mail-parser`), Outlook `.msg` (`outlook.rs` con `cfb` ed `encoding_rs`: intestazione, testo semplice, HTML o RTF compresso, messaggi allegati) e `.pst` (`outlook-pst`). RAR non è letto per la ricerca nel contenuto.
- Archivi come cartelle (`archive.rs`): un percorso che prosegue oltre un archivio (`C:\x\Log.zip\Programs\a.txt`) indica un file al suo interno. Elenco ed estrazione di un solo file avvengono in un thread a parte; il file va in `%TEMP%\Scovo-archivi\<hash>\nome` e da lì si mostra l'anteprima o si apre. Formati, tutti in Rust: ZIP (`zip`), 7z (`sevenz-rust2`), RAR 1.5-5 (`rar-reader`, port di libarchive, senza compressione RAR 7 né password), tar con gzip/bzip2/xz/zstd (`tar`, `flate2`, `bzip2`, `lzma-rust2`, `ruzstd`).
- Proprietà (`metadata.rs`): autore e titolo (Office, PDF, musica), EXIF (`kamadak-exif`), durata (`symphonia`).
- OCR facoltativo (`ocr.rs`): `Windows.Media.Ocr`, nelle lingue installate in Windows, a 300 dpi per i PDF scansionati.
- Limiti: dimensione massima per file (25 MB) e dell'indice (4 GB), configurabili.
- `throttle.rs`: priorità di background; pausa a batteria e con CPU oltre il 70%.
- I file solo online (OneDrive & co., `cloud.rs`) non vengono mai letti, così non si scaricano.

### 5.4 IA locale (facoltativa)

| | Ricerca per significato (`semantic.rs`) | Ricerca nelle foto (`vision.rs`) |
|---|---|---|
| Modello | multilingual-e5-small (MIT, ~470 MB) | CLIP ViT-B/32 (MIT, ~610 MB) |
| Esecuzione | `candle` su CPU, `tokenizers` senza dipendenze C | `candle` su CPU, dalla miniatura di Windows |
| Dati | un vettore per documento in `vectors.bin` | un vettore per foto, nuove ogni 20 min |
| Download | solo premendo "Scarica il modello", da huggingface.co | idem |

"Trova simili" usa anche un hash percettivo (`dhash`) che funziona senza modello. Il riassunto (`summary.rs`) è estrattivo: sceglie le frasi con più parole frequenti del documento, senza modello.

## 6. Interfaccia (`app.rs`)

- Finestra senza decorazioni, trasparente, sempre in primo piano, larghezza 340–1000 pt (440 di default) e altezza 956 pt; si allarga trascinando i bordi. Larga, diventa una vista a colonne. Spostamenti e ridimensionamenti passano da un thread a parte (`SetWindowPos` con `SWP_ASYNCWINDOWPOS`), così l'interfaccia non si blocca.
- Barra del titolo (alta 38 pt): icona e nome di Scovo, versione, schede di ricerca (Ctrl+N, Ctrl+W, Ctrl+Tab), metà schermo, schermo intero, chiudi (Scovo resta pronto per il doppio Ctrl).
- Vetro: "Vetro trasparente" (blur) di default, oppure Acrylic o Mica (`window-vibrancy`); "Riduci trasparenza" e contrasto elevato.
- Pannello di destra: anteprima del file oppure esplora file (percorso cliccabile, Indietro/Avanti, elenco o griglia, ordinamento, trascinamento per spostare). Esc, Alt+← e il tasto Indietro del mouse tornano indietro, nelle cartelle e nelle impostazioni.
- Impostazioni: elenco di 9 pagine stile iPhone con freccia indietro sempre visibile.
- Richiamo: doppio Ctrl/Shift/Alt con un hook `WH_KEYBOARD_LL` minimo (riconosce solo la doppia pressione), oppure combinazione personalizzata con `RegisterHotKey` (crate `global-hotkey`).
- Icone e miniature reali di Windows (Shell), lette in background e tenute come texture.
- Anteprime: miniature della Shell, testo con evidenziazione, documenti Office e OpenDocument convertiti in PDF con Office (COM) o LibreOffice se presenti (`docpdf.rs`, con stato "Preparo l'anteprima…" invece del testo provvisorio), DXF con livelli e quote e DWG con la miniatura incorporata (`cad.rs`), Ctrl+F nell'anteprima e F11 a schermo intero, `syntect` (codice), `pulldown-cmark` (Markdown), `csv` e `jetdb` (Access), `resvg` (SVG), `ab_glyph` (font), STL/OBJ, `similar` (confronto), `Windows.Data.Pdf` (pagine PDF). Audio con `rodio`/`symphonia`, video con Media Foundation.
- Memoria: le anteprime hanno un tetto di 160 MB; 2 minuti dopo che la finestra è nascosta anteprime e miniature vengono liberate.
- Accessibilità: `accesskit` (Assistente vocale, NVDA), dimensione del testo di Windows, animazioni spente se Windows le spegne.
- Lingue: le stringhe italiane sono la chiave, l'inglese è una tabella (`i18n.rs`); la lingua segue Windows.

## 7. Dati sul disco

Tutto accanto all'exe se la cartella è scrivibile, altrimenti in `%APPDATA%\Scovo`:

```
Scovo.toml                 impostazioni (TOML)
Scovo.log                  errori, solo in locale
Scovo-crash.txt            segno di un crash, letto al riavvio per proporre la segnalazione
Scovo-data\
  recent.txt               file aperti (frecency)
  choices.txt              ricerca → file scelto
  tags.txt                 etichette e preferiti
  collections.txt          raccolte
  opens.log                cronologia delle aperture (cronologia del giorno, "usati insieme")
  watched\                 ricerche sorvegliate e file già visti
  semantic\  vision\       modelli scaricati (in comune tra i PC)
  pc\<NOME-PC>\            solo per questo PC:
    index.bin              indice dei nomi (LZ4)
    content\               indice Tantivy
    vectors.bin …          vettori dell'IA
plugins\                   plugin .wasm
```

Su una chiavetta usata su più PC, impostazioni, etichette, preferiti, raccolte e ricerche salvate sono in comune; gli indici sono per PC. I file di testo sono righe separate da tabulazioni con un limite di righe (es. 2000 per `recent.txt`).

## 8. Sicurezza e privacy

- **Nessuna telemetria**. Connessioni: controllo aggiornamenti su `api.github.com` (al massimo una volta al giorno, disattivabile), download dei modelli da huggingface.co solo su richiesta, "Segnala un problema" che apre il browser.
- **Aggiornamenti** (`update.rs`): legge l'ultima release di GitHub (una volta al giorno, oppure col pulsante "Cerca aggiornamenti"), scarica l'exe e il suo `.sha256`, verifica l'hash, sostituisce l'exe solo dopo il clic su "Aggiorna ora" o "Installa" (o da solo, se attivato, quando Scovo non è usato da 2 minuti) e tiene `scovo.old.exe` per tornare indietro.
- **Permessi**: l'app è `asInvoker`; solo l'aiutante `--indexer` è elevato, con la pipe protetta descritta in 4.3.
- **Cartelle private**: sblocco con Windows Hello (`Security.Credentials.UI`) o PIN salvato come hash lento con sale; si richiudono dopo 5 minuti.
- **Plugin** (`plugins.rs`): WebAssembly eseguito con `wasmi`, senza nessuna funzione di sistema importata (niente file, rete, processi), memoria massima 256 MB, limite di istruzioni, file oltre 64 MB non passati. Interfaccia in [PLUGINS.md](../PLUGINS.md).
- **Eliminazione sicura** (`shred.rs`): sovrascrittura casuale e poi a zeri, flush, nome casuale, cancellazione. Efficace su dischi e chiavette, "il più possibile" sugli SSD.
- **Avvisi ransomware** (`guard.rs`): dai cambiamenti NTFS in tempo reale, segnala molti file riscritti in un minuto, estensioni come `.locked`/`.encrypted`, note di riscatto, raffiche di copie. Non modifica nulla.
- **Integrazione con Windows** solo nel registro dell'utente (HKCU): menu di Esplora file, associazione dei file `.scovo`, AUMID per le notifiche, avvio automatico.

## 9. Build, test e CI

### In locale

```
cargo test                      # unit test
cargo build --release           # target/release/scovo.exe (profilo release: LTO, codegen-units=1, strip)
scovo.exe --self-test           # prova rapida senza finestra
SCOVO_ROOT=~/cartella cargo run # su Linux, solo per lo sviluppo dell'interfaccia
```

`build.rs` incorpora icona, manifest e dati della versione (prodotto, autore, copyright, "Creato da Kushniriuk D.") con `winresource`.

Nelle build di debug alcune variabili d'ambiente aprono direttamente una schermata, per fare screenshot: `SCOVO_QUERY`, `SCOVO_SETTINGS` + `SCOVO_TAB`, `SCOVO_PREVIEW`, `SCOVO_PALETTE`, `SCOVO_HELP`, `SCOVO_WELCOME_STEP`, `SCOVO_TIMELINE`, `SCOVO_BASKET`, `SCOVO_SUMMARY`, `SCOVO_BULK`, `SCOVO_DIFF`, `SCOVO_CLEANUP`, `SCOVO_MARK`, `SCOVO_CTRL`. Nelle build di release sono ignorate.

### Test automatici

- **102 unit test** in tutti i moduli (sintassi, ricerca, estrazione, rinomina in blocco, plugin con il plugin di esempio compilato in wasm, ecc.).
- **Qualità dei risultati** (`quality/`): un PC finto (`files.txt`) e 47 ricerche con il file atteso in cima (`ranking.txt`); se anche una peggiora, il test fallisce.
- **Budget di prestazioni** (`perf_budget`, release): costruzione, salvataggio, caricamento dell'indice e 8 ricerche su 1 milione di file, con tempi massimi.

### GitHub Actions (`.github/workflows/build.yml`)

| Job | Runner | Cosa fa |
|---|---|---|
| `windows` | windows-latest | compila il plugin di esempio e lancia `cargo test` (controllo obbligatorio delle PR) |
| `perf` | windows-latest | budget di prestazioni |
| `confronto-everything` | windows-latest | `--bench --everything` contro Everything 1.4.1.1026; tabella nel riepilogo, non blocca |
| `arm64` | windows-11-arm | test in release e `--self-test` su un vero PC ARM64 |
| `build` | windows-latest | exe x64 e ARM64, disinstallazione e installer, `--self-test`, prova vera di installazione e disinstallazione, firma Azure Trusted Signing (se ci sono i segreti `AZURE_*`), zip portatile, `.sha256` |
| `release` | ubuntu-latest | con *Run workflow* e la casella *publish* (o con un tag `vX.Y.Z`): crea la release con la versione letta da `Cargo.toml` |

### Rilasciare una versione

1. Aggiorna `version` in `Cargo.toml` e `installer/Cargo.toml` (e `Cargo.lock`), aggiungi la versione in `CHANGELOG.md` e unisci su `main`.
2. Su GitHub: Actions › build › *Run workflow* su `main`, spunta *publish*. La versione viene letta da `Cargo.toml`: non va scritta.
3. La release `vX.Y.Z` contiene per x64 e ARM64 `Scovo-Setup-*.exe`, `Scovo-portatile-*.zip`, `Scovo-*.exe` e i rispettivi `.sha256`. I modelli per winget sono in `packaging/winget`.

Gli exe non sono ancora firmati: la firma parte da sola quando nel repository ci sono i segreti `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_SIGNING_ENDPOINT`, `AZURE_SIGNING_ACCOUNT`, `AZURE_CERT_PROFILE`.

## 10. Dipendenze principali

Tutte in Rust (le API di Windows sono chiamate con i crate ufficiali `windows`/`windows-sys`).

| Scopo | Crate |
|---|---|
| Interfaccia | `eframe`, `egui`, `window-vibrancy`, `accesskit` (via eframe), `rfd` (finestre Apri/Salva), `tray-icon`, `global-hotkey` |
| Indice e ricerca | `rayon`, `memchr`, `parking_lot`, `regex`, `lz4_flex`, `notify`, `chrono` |
| Contenuto | `tantivy`, `pdf-extract`, `lopdf`, `zip`, `quick-xml`, `sevenz-rust2`, `mail-parser`, `cfb`, `encoding_rs`, `outlook-pst`, `kamadak-exif` |
| Archivi come cartelle | `zip`, `sevenz-rust2`, `rar-reader`, `tar`, `flate2`, `bzip2`, `lzma-rust2`, `ruzstd` |
| Anteprime e media | `image`, `syntect`, `pulldown-cmark`, `resvg`, `ab_glyph`, `csv`, `jetdb`, `similar`, `symphonia`, `rodio` |
| IA | `candle-core`, `candle-nn`, `candle-transformers`, `tokenizers` |
| Plugin | `wasmi` |
| Varie | `serde`, `toml`, `serde_json`, `sha2` |

## 11. Prestazioni misurate

Benchmark del 16/12/2026 (Scovo 0.2.8, runner Windows di GitHub, disco C: con 1,39 milioni di elementi):

| | Scovo | Everything (via es.exe) |
|---|---|---|
| Lettura completa del disco C: | 2,8 s | 11,8 s |
| Avvio con l'indice salvato | 0,15 s | - |
| `notepad` | 8,6 ms | 96 ms |
| `*.dll` | 37 ms | 45 ms |
| `ext:exe` | 3,3 ms | 46 ms |
| `system32 drivers` | 8,4 ms | 78 ms |
| parola che non c'è | 194 ms (54 ms dalla 0.2.10 nel test con 3 milioni di file) | 96 ms |

I tempi di Everything includono l'avvio di es.exe (circa 36 ms).

## 12. Limiti noti

- Se Scovo viene avviato "come amministratore", Windows non permette il trascinamento verso Esplora file.
- Exe non firmati finché non c'è un account Azure Trusted Signing: SmartScreen può avvisare al primo avvio.
- RAR non letto (nessuna libreria in puro Rust).
- I nomi dei luoghi non si possono cercare con `gps:` (servirebbe un database geografico).
- Su Linux l'app compila solo per lo sviluppo dell'interfaccia: indice NTFS, OCR, Windows Hello, notifiche, menu di Esplora file e anteprime della Shell sono solo per Windows.
