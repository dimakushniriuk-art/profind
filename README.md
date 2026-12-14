# ProFind

Ricerca istantanea di file per Windows, con interfaccia in vetro. Scritto interamente in Rust. Gratuito e open source (licenza MIT).

Creato da **Kushniriuk D.**

![ProFind](docs/screenshot.png)

## Uso

- Scarica `ProFind.exe` (dagli artifact della build su GitHub Actions o dalle release) e avvialo: è portatile, non serve installarlo.
- Richiama la finestra con **Alt+Spazio** o premendo **Ctrl due volte**. Si chiude con **Esc** o cliccando altrove.
- Scrivi una o più parole: compaiono i file e le cartelle il cui nome contiene tutte le parole. `ext:pdf` filtra per estensione.
- Chip in alto (o **Tab** / **Ctrl+1…0**): Cartelle, PDF, Documenti, Immagini, Video, Audio, Archivi, Codice, App.
- **Invio** apre, **Ctrl+Invio** mostra nella cartella, **Ctrl+C** copia il percorso, tasto destro per il menu.

## Indice

- **Come amministratore**: ProFind legge direttamente la tabella NTFS (MFT) di ogni disco, indicizza milioni di file in pochi secondi e segue le modifiche in tempo reale tramite il journal USN.
- **Senza privilegi**: scansiona le cartelle (più lento, nessun aggiornamento automatico; "Ricostruisci indice" dal vassoio). Il pulsante "Indice istantaneo" in basso riavvia come amministratore.
- Dischi non NTFS (chiavette exFAT/FAT32) vengono sempre scansionati.

## Sviluppo

```
cargo test
cargo build --release          # su Windows: target/release/profind.exe
PROFIND_ROOT=~/cartella cargo run   # su Linux, solo per lo sviluppo dell'interfaccia
```

## Privacy

ProFind non invia nulla: nessuna telemetria, nessun account, nessun dato fuori dal PC. L'indice resta in memoria sul tuo computer. Le uniche connessioni previste in futuro sono il controllo facoltativo degli aggiornamenti su GitHub Releases (disattivabile) e, solo se lo chiedi tu, l'apertura di una segnalazione su GitHub nel browser.

## Requisiti

Windows 10 22H2 o Windows 11, x64 (ARM64 in arrivo).

## Licenza

MIT, vedi [LICENSE](LICENSE).
