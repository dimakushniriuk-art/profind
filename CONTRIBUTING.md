# Contribuire a Scovo

Grazie dell'interesse. Scovo è un progetto personale e gratuito: segnalazioni e proposte sono benvenute.

## Regola principale

Tutto il codice è in **Rust**. Niente HTML, CSS, JavaScript, Python o C#, niente webview. L'interfaccia usa egui/eframe. I soli file non Rust ammessi sono la configurazione della build (Cargo.toml, workflow di GitHub) e la documentazione.

## Segnalare un problema

- Dentro Scovo: Impostazioni › Aggiornamenti e info › **Segnala un problema** apre una segnalazione già compilata con versione e sistema.
- Oppure apri una [issue](https://github.com/dimakushniriuk-art/profind/issues/new/choose) con il modello "Bug".
- Allega, se puoi, `Scovo.log` (stessa cartella delle impostazioni) e i passi per riprodurre il problema.

Problemi di sicurezza: vedi [SECURITY.md](SECURITY.md), non aprire una issue pubblica.

## Proporre una modifica

1. Fai un fork e un ramo con un nome che dice cosa cambia.
2. Prima di aprire la pull request:
   ```
   cargo fmt
   cargo clippy --all-targets                                   # zero avvisi
   cargo clippy --target x86_64-pc-windows-msvc --all-targets   # anche per Windows
   cargo test
   cargo test -- --ignored collaudo_ --test-threads=1          # collaudo dell'interfaccia
   ```
3. Compila il modello della pull request (cosa cambia, come è stato verificato) e allega uno screenshot se cambia l'interfaccia.
4. La CI prova la build su Windows x64 e ARM64, i test di prestazioni e l'installazione vera.

Ogni testo visibile va in italiano e ha la sua traduzione inglese in `src/i18n.rs`.

## Sviluppo su Linux

L'interfaccia si può provare anche su Linux, senza vetro e senza le funzioni solo Windows:

```
SCOVO_ROOT=~/cartella cargo run
```

In debug, alcune variabili aprono direttamente una schermata (utile per gli screenshot): `SCOVO_QUERY`, `SCOVO_SETTINGS` con `SCOVO_TAB`, `SCOVO_PREVIEW`, `SCOVO_HELP`, `SCOVO_PALETTE`, `SCOVO_WELCOME_STEP`.

### Collaudo automatico dell'interfaccia

`src/collaudo.rs` prova l'interfaccia vera come una persona (come Playwright per il web): Scovo gira senza finestra con [egui_kittest](https://crates.io/crates/egui_kittest), i clic e i tasti passano da AccessKit (lo stesso albero dei lettori di schermo) e ogni schermata viene disegnata con wgpu in un PNG. Ogni controllo porta il numero della voce della scheda di collaudo.

```
cargo test -- --ignored collaudo_ --test-threads=1
```

Risultati in `target/collaudo/`: `voci.md` (esito per voce), `schermate/` e, se `SCOVO_RIFERIMENTI` indica una cartella di schermate precedenti, `differenze.md` e `differenze/` (pixel cambiati in rosso). Su Linux servono i driver Vulkan software (`mesa-vulkan-drivers`); senza, i controlli girano lo stesso ma senza schermate. In CI il job `collaudo` su Windows confronta le schermate con l'ultima build di `main` e mette tutto nell'artifact «collaudo». Un testo nuovo che resta in italiano con la lingua inglese fa fallire il controllo 13.13.

L'architettura è descritta in [docs/TECNICO.md](docs/TECNICO.md), i plugin in [PLUGINS.md](PLUGINS.md).

## Licenza

Contribuendo accetti che il tuo codice sia distribuito con licenza MIT, come il resto del progetto.
