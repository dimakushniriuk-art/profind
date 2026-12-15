# Plugin per Scovo

Un plugin è un file `.wasm` scritto in Rust e compilato per WebAssembly. Si mette nella cartella dei plugin (Impostazioni › Contenuto › Plugin › "Apri la cartella dei plugin") e si attiva con "Ricarica".

## Cosa può fare

- **Leggere nuovi tipi di file**: Scovo gli passa i byte del file e il plugin restituisce il testo. Il testo finisce nella ricerca nel contenuto e nell'anteprima.
- **Aggiungere comandi** al menu del tasto destro (sottomenu "Plugin"): il plugin riceve percorso e contenuto del file e restituisce un testo che Scovo mostra in una finestra.

## Sicurezza

I plugin girano dentro un interprete WebAssembly (wasmi) senza alcuna funzione del sistema: non possono aprire file, usare la rete o avviare programmi. Ogni chiamata parte da zero, ha al massimo 256 MB di memoria e un limite di istruzioni (pochi secondi). I file sopra 64 MB non vengono passati ai plugin.

## Funzioni da esportare

| Funzione | Firma | Obbligatoria |
|---|---|---|
| `memory` | memoria lineare | sì |
| `scovo_alloc` | `(len: i32) -> i32` | sì: restituisce dove Scovo può scrivere `len` byte |
| `scovo_info` | `() -> i64` | sì: JSON con `name`, `version`, `extensions`, `commands` (`id`, `label`) |
| `scovo_extract` | `(ptr: i32, len: i32) -> i64` | se `extensions` non è vuoto |
| `scovo_command` | `(id_ptr, id_len, path_ptr, path_len, data_ptr, data_len: i32) -> i64` | se `commands` non è vuoto |

I risultati sono testo UTF-8 nella memoria del plugin, restituito come `(puntatore << 32) | lunghezza`.

## Esempio

`plugins/esempio` cerca dentro i sottotitoli `.srt` e `.vtt` e aggiunge "Conta parole":

```text
rustup target add wasm32-unknown-unknown
cd plugins/esempio
cargo build --release --target wasm32-unknown-unknown
```

Il file da copiare è `target/wasm32-unknown-unknown/release/scovo_plugin_sottotitoli.wasm`.
