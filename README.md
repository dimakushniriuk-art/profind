# Scovo

Il nome viene da "scovare": trovare ciò che è nascosto.

Ricerca istantanea di file e contenuti per Windows, con interfaccia in vetro. Scritto interamente in Rust. Gratuito e open source (licenza MIT).

Creato da **Kushniriuk D.**

![Scovo](docs/screenshot.png)

**Documentazione**: [manuale utente (PDF)](docs/Manuale-Scovo.pdf) · [novità per versione](CHANGELOG.md) · [documentazione tecnica](docs/TECNICO.md) · [plugin](PLUGINS.md) · [contribuire](CONTRIBUTING.md) · [sicurezza](SECURITY.md)

## Scaricare e installare

Dalla pagina [Releases](https://github.com/dimakushniriuk-art/profind/releases) scegli (x64 per i PC normali, arm64 per i PC con processore ARM, es. Snapdragon):

- **`Scovo-Setup-x64.exe`**: installazione guidata (benvenuto, licenza, cartella, opzioni, riepilogo, installazione, fine). Installa solo per il tuo utente in `%LOCALAPPDATA%\Programs\Scovo`, quindi **non chiede permessi di amministratore**. Mette Scovo nel menu Start (e, se vuoi, sul desktop) e in **Impostazioni › App › App installate**, da dove si disinstalla. Rilanciarlo su una versione già installata la aggiorna, tenendo impostazioni e indice. Dalla prima pagina puoi scegliere anche la **versione portatile**, copiata in una cartella o su una chiavetta.
- **`Scovo-portatile-x64.zip`**: la cartella `Scovo` pronta, da copiare dove vuoi e aprire con `Scovo.exe`. Non tocca Windows.
- **`Scovo-x64.exe`**: solo l'exe portatile (è anche il file usato dagli aggiornamenti dentro Scovo).

Ogni file ha accanto il suo `.sha256` per verificarlo.

Installazione senza finestre (per script o winget): `Scovo-Setup-x64.exe --silent` (opzioni: `--dir CARTELLA`, `--desktop`, `--no-start-menu`, `--portable`). Disinstallazione: `"Disinstalla Scovo.exe" --silent` (aggiungi `--delete-data` per togliere anche impostazioni e indice).

La disinstallazione toglie anche quello che Scovo ha aggiunto a Windows da solo: menu "Cerca con Scovo qui", apertura dei file `.scovo`, avvio con Windows e indice veloce (attività pianificate; se servono, chiede una volta i permessi di amministratore).

Scovo gira come un programma normale. Per l'**indice istantaneo** (lettura diretta della tabella NTFS, milioni di file in pochi secondi e aggiornamento in tempo reale) un piccolo aiutante di Scovo legge i dischi con i permessi di amministratore: Windows lo chiede **una volta sola** (UAC), poi Scovo registra un'attività pianificata su quel PC e non lo chiede più. Si può spegnere in Impostazioni › Cartelle di ricerca; se dici di no, Scovo scorre le cartelle normalmente (più lento, senza aggiornamento in tempo reale). L'aiutante comunica solo con la finestra di Scovo dell'utente che l'ha avviato e si chiude con lei.

### "Windows ha protetto il PC" (SmartScreen)

Finché gli exe non sono firmati, al primo avvio Windows può mostrare questo avviso: premi **Ulteriori informazioni › Esegui comunque**. La build è pronta per la firma con [Azure Artifact Signing](https://learn.microsoft.com/windows/apps/package-and-deploy/code-signing-options): si attiva da sola quando nel repository ci sono i segreti `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_SIGNING_ENDPOINT`, `AZURE_SIGNING_ACCOUNT`, `AZURE_CERT_PROFILE`, e firma Scovo.exe, la disinstallazione e l'installer. Anche firmato, un programma nuovo può ricevere l'avviso finché non si fa una reputazione; con la stessa firma la reputazione passa da una versione all'altra.

## Da chiavetta USB

Copia l'exe sulla chiavetta e avvialo da lì. Impostazioni (`Scovo.toml`) e indici (`Scovo-data`) vengono salvati accanto all'exe, quindi sulla chiavetta: sul PC non resta nulla, a parte l'avvio automatico se lo attivi. La cartella `Scovo-data` è esclusa dalla ricerca.

- La chiavetta deve avere spazio per l'indice del contenuto (al massimo quanto impostato, 4 GB di default) e, se la usi, per il modello della ricerca per significato (circa 470 MB).
- L'avvio automatico funziona solo se la chiavetta è inserita quando accedi a Windows.
- Se la chiavetta è in sola lettura, Scovo usa `%APPDATA%\Scovo` sul PC.
- **Aggiornamenti sulla chiavetta**: con "Installale da sola" (Impostazioni › Aggiornamenti e info) la nuova versione si scarica, si verifica con SHA-256 e sostituisce l'exe sulla chiavetta quando Scovo non è in uso da 2 minuti. La versione precedente resta accanto (`scovo.old.exe`) e "Torna alla versione precedente" la ripristina. Spenta di default: senza, Scovo chiede prima di installare.
- Usata su più PC, la chiavetta tiene **impostazioni, preferiti, etichette e ricerche salvate in comune**, e un **indice separato per ogni PC** (`Scovo-data\pc\NOME-PC`). Gli indici di altri PC si vedono ed eliminano nelle impostazioni.

## Uso

- Richiama la finestra premendo **Ctrl due volte** (scorciatoia modificabile nelle impostazioni). Si chiude con **Esc**, cliccando altrove o con la **X** in alto; Scovo resta pronto per il prossimo doppio Ctrl (si esce dall'icona nell'area di notifica).
- **Barra del titolo** come in Windows: icona, nome e versione, **schede di ricerca** (**+** o Ctrl+N per una nuova, Ctrl+W chiude, Ctrl+Tab passa alla successiva), metà schermo (sinistra, poi destra), schermo intero (anche con doppio clic sulla barra) e chiudi.
- Scrivi una o più parole: compaiono i file e le cartelle che le contengono nel nome e, sotto, i file che le contengono nel testo.
- Filtri in alto, tutti visibili come icone: **Tutti** per primo, poi ogni tipo scelto (Cartelle, PDF, Documenti, Fogli…). Se la finestra è stretta le icone vanno a capo su più righe. Clic = un filtro, **Ctrl+clic** ne aggiunge altri. Visibilità e ordine si scelgono nelle impostazioni; i nomi sotto le icone si attivano in Impostazioni › Aspetto (altrimenti compaiono passando col mouse).
- La finestra si allarga o si stringe trascinando il bordo destro o sinistro (o da Impostazioni › Aspetto) e riapre con la stessa larghezza.
- Ordinamento per nome, data, dimensione, tipo o percorso; raggruppamento predefinito cartelle, poi file, poi immagini.
- **Doppio clic** o **Invio** apre, **Ctrl+Invio** mostra nella cartella, **Ctrl+C** copia il percorso, **F2** rinomina, **Canc** sposta nel cestino, tasto destro per il menu completo.
- **Ctrl+Shift+C** copia il file e **Ctrl+Shift+X** lo taglia, da incollare in Esplora file, in una mail o in una chat; **Ctrl+Shift+K** lo copia e **Ctrl+Shift+M** lo sposta in una cartella a scelta.
- I file che apri spesso e di recente salgono in cima ai risultati.
- Mentre scrivi compaiono suggerimenti (filtri come `date:`, `size:`, `ext:` e ricerche già fatte): **Tab** accetta il primo.
- La **stella** nella barra (o **Ctrl+S**) salva la ricerca; con la barra vuota vedi ricerche salvate e recenti, e **Alt+1…9** richiama quelle salvate.
- **Calcolatrice**: scrivi `2+2*10`, `15% * 80` o `=123/4` e premi Invio per copiare il risultato.
- **Comandi di Windows**: scrivi per esempio `wifi`, `bluetooth`, `stampanti`, `gestione attività` o `cestino` e clicca la voce che compare (con `>` davanti, Invio la apre).
- Nell'anteprima di testi e documenti le parole cercate sono evidenziate e la pagina scorre alla prima.
- Se i risultati esatti sono pochi, Scovo aggiunge in fondo i nomi con un errore di battitura (es. `fatura` trova `fattura`).
- **Linguaggio naturale**, in italiano o inglese: `pdf di marzo sulle fatture`, `foto della settimana scorsa scattate con iphone`, `video più lunghi di 10 minuti`, `documenti scritti da Mario Rossi`. Sotto la barra compare come Scovo ha letto la richiesta.
- **Proprietà dei file** (con la ricerca nel contenuto attiva): `autore:rossi` e `titolo:` (Office, PDF, musica), `fotocamera:canon` e `gps:` (EXIF delle foto), `durata:>10m` (audio e video). I nomi dei luoghi non si possono cercare: servirebbe un database geografico, che Scovo non scarica.
- Operatori: spazio o `AND` = tutte le parole, `|` o `OR` = una delle due, `-parola` o `NOT parola` = escludi, `/regex/` = espressione regolare.
- **Anteprime**: codice con i colori della sintassi, Markdown formattato, tabelle `.csv` e database Access (`.mdb`, `.accdb`) come griglia ordinabile (clic sull'intestazione), disegni SVG, font, modelli 3D (`.stl`, `.obj`), audio e video riprodotti nel pannello (Spazio sulla copertina o il pulsante ▶, barra per spostarsi).
- **Confronta**: seleziona due file con Ctrl+clic e premi "Confronta" nella barra in basso (o cercalo in Ctrl+K): le righe diverse sono evidenziate affiancate.
- **Ctrl+K**: tutte le azioni in un elenco; scrivi parte del nome ("sposta", "testo") e premi Invio. Accanto a ogni voce c'è la sua scorciatoia.
- **Raccolta temporanea** (Ctrl+B): metti da parte file trovati con ricerche diverse, poi copiali, spostali, comprimili o etichettali tutti insieme dalla barra in basso. Resta finché chiudi Scovo.
- **Copia il testo del file** (Ctrl+Shift+E): mette negli appunti il testo di PDF, documenti Office, mail e, con l'OCR, delle immagini.
- **Riassunto del file** (Ctrl+Shift+U): le 5 frasi che dicono di più, scelte dal testo del file. Funziona sul PC, senza internet e senza modelli da scaricare.
- **Ricerche sorvegliate**: clic destro sulla stella (o "Avvisami" in Ctrl+K) e Scovo ti avvisa quando arrivano file nuovi per quella ricerca: notifica di Windows e una barra in cima alla finestra. Vale anche per i file arrivati mentre Scovo era chiuso.
- **Cronologia del giorno** (Ctrl+H): i file modificati e aperti in un giorno, ora per ora; frecce per cambiare giorno.
- **Usati insieme**: nel menu col tasto destro, i file che di solito apri a pochi minuti da quello scelto.
- **Trascina** uno o più risultati in Esplora file, sul desktop, in una mail o in un'altra app, come da Esplora file.
- Sopra l'anteprima: **Apri**, **Mostra nella cartella**, "pagina X di Y" nei PDF e le frecce (o **F3** / **Shift+F3**) per passare da una parola trovata alla successiva.
- Con più file selezionati compare in basso una barra con Copia, Taglia, Sposta, ZIP e Cestino. Passando sopra una riga compaiono i pulsanti "apri cartella" e "copia".
- **F1** o **?** mostrano tutte le scorciatoie.
- Testi più grandi o più piccoli in Impostazioni › Aspetto (di default segue la dimensione del testo di Windows); "Riduci trasparenza" usa uno sfondo pieno. Le animazioni seguono l'impostazione di Windows. Supporta i lettori di schermo (Assistente vocale, NVDA).
- **Selezione multipla**: Ctrl+clic, Shift+clic o Ctrl+A (dopo le frecce); copia, taglia, sposta, cestino e ZIP agiscono su tutti i file scelti. **Ctrl+Shift+Z** comprime in ZIP accanto al file.
- **Annulla (Ctrl+Z)**: rinomina, sposta, copia, ZIP e cestino si annullano, dall'ultima operazione in su (fino a 50). I file tolti dal cestino tornano dove erano.
- **Rinomina in blocco** (F2 con più file, o Ctrl+Shift+R): trova e sostituisci (anche con espressioni regolari e gruppi `$1`), prefisso, suffisso, numerazione, maiuscole/minuscole. L'anteprima mostra ogni nuovo nome e segnala nomi doppi, già esistenti o non validi prima di toccare qualsiasi file; anche gli scambi di nome (a ↔ b) funzionano.
- **Menu del tasto destro**: "Apri nel terminale" (Windows Terminal, o PowerShell; Ctrl+Shift+T), "Copia percorso come" (completo, tra virgolette, solo nome, senza estensione, cartella, barre /, `file:///`, percorso WSL, link Markdown) e "Condividi…" (finestra di condivisione di Windows).
- **Raccolte**: tasto destro › "Aggiungi a raccolta" (Ctrl+Shift+A) mette insieme file sparsi senza spostarli; `raccolta:viaggio` li mostra come un'unica cartella, `raccolta:` mostra tutte le raccolte.
- **Cronologia**: `recenti:` elenca i file aperti da Scovo, dal più recente (anche `recenti:pdf`).
- **Aspetto** (Impostazioni › Aspetto): colore di accento (quello di Windows o 9 colori), vetro più pieno o più trasparente, contrasto elevato (segue i temi a contrasto di Windows), righe comode o compatte. Le date recenti si leggono come "Oggi 14:32", "Ieri", "Lunedì".
- **Cartelle private** (Impostazioni › Privacy e sicurezza): i file dentro non compaiono nei risultati, nel contenuto o in anteprima finché non le sblocchi con Windows Hello o con un PIN (Ctrl+L). Si richiudono dopo 5 minuti o alla chiusura. Il PIN è salvato solo come hash con sale.
- **Elimina in modo sicuro** (tasto destro, Ctrl+Shift+Canc): sovrascrive il contenuto, cambia il nome e cancella; non passa dal cestino. Sicuro su dischi tradizionali e chiavette, "il più possibile" sugli SSD (che possono tenere copie interne).
- **Avvisi su attività sospette** (con l'indice istantaneo): file rinominati in `.locked`/`.encrypted` o note di riscatto, centinaia di file cambiati in un minuto, raffiche di copie. Scovo avvisa soltanto; si spegne in Impostazioni › Privacy e sicurezza.
- **Griglia di miniature** per foto e video: pulsante accanto a "Ordina" o **Ctrl+G**; nella griglia le frecce si muovono tra le miniature.
- **Impostazioni** come sul telefono: un elenco di 9 pagine (Aspetto, Tasti e avvio, Cartelle di ricerca, Contenuto e IA, Risultati, Organizza, Privacy e sicurezza, Plugin, Aggiornamenti e info) con una casella per cercare un'opzione; ogni pagina ha blocchi arrotondati e tutto allineato a sinistra. La freccia in alto a sinistra (o Esc, Alt+← o il tasto Indietro del mouse) torna all'elenco e, dall'elenco, alla ricerca. La sintassi di ricerca è nella guida (**?** o F1).

  ![Impostazioni](docs/impostazioni.png)

- **Filtri come etichette**: quello che Scovo ha capito della ricerca compare sotto le icone (`PDF ×`, `Data: 14/12/2026 ×`, `senza bozza ×`), anche quando scrivi come parli ("pdf di ieri"). Un clic sulla × toglie quel filtro.
- **Pagina iniziale**: prima di scrivere vedi l'elenco completo dei file aperti di recente. La **X** nella barra di ricerca la svuota e ci riporta.
- **Quando non trova niente** propone come allargare la ricerca: togliere un filtro alla volta, cercare in una cartella esclusa, dentro i file o in tutti i dischi.
- I percorsi lunghi si accorciano al centro (`C:\…\Fatture\2026`); dal tasto destro "Apri una cartella del percorso" apre una qualsiasi delle cartelle che lo compongono. Sotto i risultati una riga mostra i tasti utili in quel momento (si spegne in Impostazioni › Aspetto).

  ![Pagina iniziale, filtri come etichette, nessun risultato](docs/semplicita.png)

- **Perché è in lista**: accanto al file una parola dice come è stato trovato (*nome e testo*, *nel testo*, *per significato*, *scelto altre volte*). Anche i file trovati per nome mostrano la frase in cui compare la parola, se c'è anche dentro, e la frase parte poco prima della parola.
- **Impara dalle tue scelte**: se dopo "fatt" apri sempre la stessa fattura, la prossima volta è in cima (anche scrivendo "fattura" o "fatt"). Senza gruppi, nome e contenuto stanno in un'unica classifica.
- **Anteprima sul punto giusto**: un PDF si apre alla prima pagina che contiene la parola cercata; in Excel e CSV le celle che la contengono sono evidenziate e la prima è già in vista.
- **Vista a colonne** quando la finestra è larga: nome, cartella, modificato, dimensione, tipo; un clic sul titolo della colonna ordina.

  ![Motivi dei risultati e vista a colonne](docs/risultati.png)

- **Navigare nelle cartelle**: nella lista **→** entra nella cartella selezionata (o in quella del file) e **←** torna su, senza aprire Esplora file. Si può anche scrivere `in:"C:\Progetti"` (o `dentro:`) per vedere solo ciò che c'è direttamente lì dentro, dalla A alla Z.
- **Finestre Apri e Salva**: se richiami Scovo mentre è aperta la finestra Apri o Salva di un programma, in alto compare "Invio porta la cartella nella finestra". Invio (o doppio clic) porta quella finestra nella cartella scelta, o nella cartella del file con il suo nome già scritto.
- **"Cerca con Scovo qui"** nel menu del tasto destro di Esplora file (Impostazioni › Tasti e avvio, spenta di default): su cartelle, dischi e spazio vuoto di una cartella. Scritta nel registro dell'utente, senza permessi di amministratore; se Scovo è su una chiavetta si aggiorna a ogni avvio.
- **Vetro** (Impostazioni › Aspetto › Vetro): di default "Vetro trasparente", che lascia vedere quello che c'è dietro; in alternativa Acrylic o Mica, più pieni.
- **Esplora file a destra**: un clic su una cartella la apre nel pannello di destra, con percorso cliccabile, **‹ Indietro** / Avanti, elenco o griglia di icone e ordinamento; un clic su un file mostra l'anteprima, il doppio clic lo apre. Trascinando un file su una cartella lo sposti (Ctrl+Z annulla). Esc, Alt+← e il tasto Indietro del mouse tornano indietro.
- **Archivi come cartelle**: un clic su un file **ZIP, 7z, RAR, TAR** (anche `.tar.gz`, `.tgz`, `.tar.bz2`, `.tar.xz`, `.tar.zst`) o su un singolo `.gz`/`.bz2`/`.xz`/`.zst` lo apre nel pannello di destra come una cartella: si entra nelle sottocartelle, si torna con **‹ Indietro**, un clic su un file mostra l'anteprima, il doppio clic (o **Apri**) lo apre con il suo programma. Anche gli archivi dentro altri archivi si aprono. Il file viene copiato solo lui in `%TEMP%\Scovo-archivi` (le copie si cancellano dopo un giorno); le modifiche fatte alla copia non tornano nell'archivio. Non si aprono: file protetti da password, RAR creati con la compressione nuova di WinRAR 7, RAR molto vecchi (1.5-2.x), immagini ISO/IMG/DMG.
- **Anteprime impaginate**: Word, Excel, PowerPoint e OpenDocument si vedono come pagine, come i PDF, se sul PC c'è Microsoft Office o LibreOffice (mentre le prepara compare "Preparo l'anteprima…"). Disegni **DXF** con i colori dei livelli, livelli attivabili uno per uno, misure e quote; **DWG** con la miniatura salvata nel file.
- **Ctrl+F** cerca dentro l'anteprima, **F11** la mostra a schermo intero.
- Il testo dell'anteprima si copia come in ogni programma: selezione con il mouse e **Ctrl+C**, **Ctrl+A** per selezionare tutto, tasto destro per **Copia**, **Seleziona tutto** e **Copia tutto il testo** (anche tabelle, PDF e documenti Office).

  ![Navigare nelle cartelle](docs/cartelle.png)

- **Tieni premuto Ctrl** per vedere cosa fa ogni tasto con Ctrl; **Ctrl+,** apre le impostazioni. Il messaggio "Ctrl+Z per annullare" in basso si può anche cliccare.
- Apertura e chiusura con una breve dissolvenza e un leggero ingrandimento (spente se in Windows sono disattivati gli effetti di animazione).
- **Regole automatiche** (Impostazioni › Organizza): "i PDF in Download con *fattura* nel nome vanno in `Documenti\Fatture\{anno}`". Si provano con Anteprima, si lanciano con Applica ora o da sole ogni minuto; ogni esecuzione si annulla con Ctrl+Z. Guardano solo i file direttamente nella cartella indicata e lasciano stare i download non finiti.
- **Pulizia guidata dei Download** (Impostazioni › Organizza, o scrivi "pulizia"): download non finiti, copie doppie, archivi già estratti, setup vecchi, file molto grandi o fermi da 6 mesi. Gli ultimi due non sono spuntati in partenza; tutto va nel cestino.
- **Preferiti ed etichette**: **Ctrl+D** aggiunge ai preferiti, **Ctrl+T** apre le etichette (`#lavoro`, `#famiglia`…). Si cercano con `fav:` e `tag:lavoro`; con la barra vuota compaiono preferiti ed etichette.
- **Duplicati e file pesanti**: `dupe:` trova i file con contenuto identico (stessa dimensione, poi stesso contenuto verificato con SHA-256), il più spreco prima; `big:` mette i file più grandi in cima. Si combinano con gli altri filtri, es. `dupe: path:Download` o `big: type:video`. Scrivere "duplicati" o "file pesanti" propone lo strumento.

### Ricerca avanzata

| Scrivi | Trova |
|---|---|
| `fattura 2024` | nomi che contengono entrambe le parole |
| `"verbale riunione"` | la frase esatta |
| `foto OR video`, `foto\|video` | l'una o l'altra |
| `-bozza` | esclude i nomi con "bozza" |
| `*.pdf`, `rep?rt` | caratteri jolly |
| `regex:^IMG_\d+` | espressione regolare |
| `ext:pdf,docx` | per estensione |
| `type:immagini` | per categoria |
| `size:>10mb`, `size:1mb..50mb` | per dimensione |
| `date:oggi`, `date:>2024-01-01` | per data di modifica |
| `path:progetti\clienti` | nel percorso |
| `folder:` / `file:` | solo cartelle / solo file |
| `tag:lavoro`, `fav:` | con etichetta / preferiti |
| `big:` | i file più grandi in cima |
| `dupe:` | file identici (duplicati) |


## Indice

- **Nomi**: legge direttamente la tabella NTFS (MFT) di ogni disco e segue le modifiche in tempo reale tramite il journal USN. Dischi non NTFS (chiavette exFAT/FAT), esterni e di rete vengono letti cartella per cartella e poi **seguiti anche loro in tempo reale** con le notifiche di Windows sulle cartelle: dopo una modifica, 2 secondi di calma e quel disco viene riletto.
- L'indice dei nomi viene salvato su disco (compresso, circa 40 byte per file): al riavvio la ricerca è pronta subito (circa 0,4 secondi per 3 milioni di file nei test), mentre l'aggiornamento completo prosegue in background.
- **OCR** (facoltativo): legge il testo di immagini e PDF scansionati a 300 dpi, ingrandisce le immagini piccole e riprova le pagine girate di lato.
- **Contenuto**: testo e codice, PDF, Word/Excel/PowerPoint, OpenDocument, **e-book EPUB**, pagine **HTML**, **RTF** e **Markdown** (letti come testo, senza tag né simboli), archivi **ZIP e 7z** (nomi dei file contenuti e loro testo), **e-mail** `.eml`, Outlook `.msg` (mittente, destinatari, oggetto, testo, allegati) e caselle Outlook `.pst`. Cartelle, dimensione massima per file e spazio massimo dell'indice si scelgono nelle impostazioni. I RAR per ora non sono letti, per restare con librerie tutte in Rust.
- L'indicizzazione del contenuto lavora a bassa priorità e **si mette in pausa** quando il PC va a batteria o quando altri programmi usano più del 70% della CPU (disattivabile nelle impostazioni).
- **OCR** (facoltativo, spento di default): legge il testo nelle immagini e nei PDF scansionati con il motore OCR integrato in Windows, nelle lingue installate.
- **Ricerca per significato** (facoltativa, spenta di default): trova documenti che parlano di ciò che cerchi anche con parole diverse (es. "contratto affitto" trova "locazione"). Usa il modello [multilingual-e5-small](https://huggingface.co/intfloat/multilingual-e5-small) (licenza MIT, circa 470 MB), scaricato una sola volta su richiesta e poi eseguito sul PC, senza internet.
- Impostazioni e indice stanno accanto all'exe se la cartella è scrivibile, altrimenti in `%APPDATA%\Scovo`.

## Cartelle di ricerca

- In **Impostazioni › Cartelle di ricerca** (e al primo avvio, con «Scelgo io le cartelle») c'è l'elenco delle cartelle in cui cercare, una per riga: cartelle del PC, dischi esterni, cartelle condivise e di un server (`\\server\cartella`). Ogni riga mostra il tipo, lo stato (in tempo reale, scollegata, non raggiungibile…), quanti file contiene, e ha i pulsanti per spegnerla, aprirla o toglierla.
- **Condividere l'elenco**: «Esporta…» salva cartelle ed esclusioni in un file `.scovo`. Chi lo riceve lo apre con un doppio clic (Scovo si registra da solo per i file `.scovo`, solo per l'utente e senza permessi di amministratore), lo trascina nella finestra o usa «Importa…»: le cartelle che non aveva vengono aggiunte e l'indice si aggiorna. I percorsi dentro la propria cartella utente vengono salvati come `%USERPROFILE%` e diventano quelli di chi importa.

## Cloud, NAS e dischi scollegati

- **OneDrive, Google Drive, Dropbox e iCloud**: Impostazioni › Cartelle di ricerca › Cloud e rete mostra le cartelle trovate sul PC, con "Aggiungi" se non sono già nell'indice.
- **File solo online**: si trovano per nome, ma Scovo non ne legge mai il contenuto da solo (contenuto, foto, duplicati), così il servizio cloud non li scarica.
- **NAS e cartelle di rete**: aggiungi il percorso `\\server\cartella`; viene riscansionato a intervalli (Indice › Riscansiona).
- **Dischi scollegati**: per dischi USB, altri dischi e cartelle di rete Scovo salva l'elenco dei file. Quando non sono collegati i loro file restano cercabili, segnati "scollegato"; aprirli dice che il disco non c'è.

![Disco scollegato](docs/scollegati.png)

## Plugin

Plugin scritti in Rust e compilati in WebAssembly aggiungono nuovi tipi di file alla ricerca nel contenuto e comandi al menu del tasto destro. Girano isolati (nessun accesso a file, rete o sistema). Come scriverne uno: [PLUGINS.md](PLUGINS.md); esempio pronto in [plugins/esempio](plugins/esempio) (sottotitoli `.srt`/`.vtt` e "Conta parole").

![Cloud e plugin](docs/cloud-plugin.png)

## Foto e file simili

- **Cerca nelle foto per quello che mostrano**: `foto:"cane in spiaggia"`, oppure in italiano normale "foto con un cane al mare". Si attiva in Impostazioni › Contenuto e IA e scarica una volta sola il modello CLIP (circa 610 MB, da huggingface.co). Tutto avviene sul PC, senza internet. Le foto vengono analizzate in background, ogni 20 minuti si aggiungono le nuove. Senza modello la ricerca cerca le parole nei nomi delle immagini.
- **Trova simili** (tasto destro o Ctrl+Shift+S, oppure `simili:"percorso"`): per una foto trova copie ridimensionate, ritagliate o in bianco e nero anche senza modello, e con il modello anche foto della stessa scena; per un documento trova quelli con contenuto simile; per gli altri file quelli con nome simile.

![File simili](docs/file-simili.png)

## Affidabilità

- **Aggiornare**: Impostazioni › Aggiornamenti e info › **Cerca aggiornamenti**. Se c'è una versione nuova compare **Aggiorna ora**: scarica, verifica l'hash e riavvia Scovo, solo dopo il clic. Le impostazioni restano e "Torna alla versione precedente" annulla l'aggiornamento.
- **Dopo un crash**: al riavvio Scovo lo dice e propone "Segnala il problema", che apre su GitHub una segnalazione già compilata con le ultime righe del log. Non parte nulla senza il tuo clic.
- **Controllo dell'indice**: 3 minuti dopo l'avvio e poi ogni 6 ore Scovo verifica un campione di 400 file sul disco. Se più del 10% non c'è più, o l'indice è pieno di voci cancellate, lo ricostruisce da solo. L'indice salvato ha un codice di controllo: se il file è rovinato viene rifatto invece di essere usato. Esito e pulsante "Controlla ora" in Impostazioni › Aggiornamenti e info.
- **Memoria**: le anteprime in memoria hanno un tetto (160 MB); dopo 2 minuti con la finestra nascosta anteprime e miniature vengono liberate e la memoria restituita a Windows. L'indice resta, quindi la ricerca è sempre istantanea. Con 1 milione di file l'indice occupa circa 90 byte per file.
- **Prestazioni controllate a ogni modifica**: la build su GitHub misura costruzione, salvataggio e caricamento dell'indice e 8 ricerche tipo su 1 milione di file, e fallisce se diventano molto più lente.
- **Qualità dei risultati**: `quality/files.txt` è un PC finto ma realistico, `quality/ranking.txt` elenca 47 ricerche con il file che una persona si aspetta in cima. A ogni modifica il test le prova tutte e fallisce se anche una sola peggiora. Per aggiungere un caso basta una riga.
- **Confronto con Everything**: `scovo.exe --bench --everything <cartella con Everything.exe ed es.exe>` misura lettura del disco C: e ricerche di Scovo ed Everything sullo stesso PC. La build su GitHub lo esegue a ogni modifica e mette la tabella nel riepilogo della run (job `confronto-everything`).

  Risultato del 16/12/2026 (Scovo 0.2.8, PC Windows di GitHub, disco C: con 1,39 milioni di elementi, Everything 1.4.1.1026). Everything risponde tramite es.exe, che da solo impiega circa 36 ms:

  | | Scovo | Everything (via es.exe) |
  |---|---|---|
  | Lettura completa del disco C: | 2,8 s | 11,8 s |
  | Avvio con l'indice salvato | 0,15 s | - |
  | `notepad` | 8,6 ms | 96 ms |
  | `*.dll` | 37 ms | 45 ms |
  | `ext:exe` | 3,3 ms | 46 ms |
  | `system32 drivers` | 8,4 ms | 78 ms |
  | parola che non c'è (`zzqqxx`) | 194 ms | 96 ms |

  Con zero risultati Scovo prova anche le parole con un errore di battitura, ed era lì che perdeva. Dalla versione 0.2.10 quel controllo scarta subito i nomi che non possono corrispondere: nel test con 3 milioni di file una parola che non c'è passa da 257 a 54 ms. I conteggi non sono uguali perché i due programmi contano in modo diverso (per esempio i collegamenti fisici e le cartelle).

## Privacy

Scovo non invia nulla: nessuna telemetria, nessun account, nessun dato fuori dal PC. L'indice resta sul tuo computer. Le uniche connessioni sono:

- il controllo degli aggiornamenti su GitHub Releases, al massimo una volta al giorno (o quando premi "Cerca aggiornamenti"), disattivabile nelle impostazioni; l'aggiornamento si installa solo se lo confermi (o da solo, se attivi "Installale da sola"), e solo dopo la verifica SHA-256;
- solo se attivi la ricerca per significato o nelle foto e premi "Scarica il modello", il download del modello da huggingface.co;
- "Segnala un problema", che apre una segnalazione precompilata su GitHub nel tuo browser; non parte nulla senza di te.

Gli errori vengono scritti solo nel file locale `Scovo.log`.

## Requisiti

Windows 10 22H2 o Windows 11, x64 o ARM64. Schermi ad alta risoluzione e più monitor supportati.

## Limiti noti

- Se avvii Scovo tu stesso "come amministratore", Windows non permette di trascinare i file verso Esplora file: avvialo normalmente.
- Gli exe non sono ancora firmati digitalmente: al primo avvio SmartScreen può mostrare un avviso. La build è pronta per Azure Trusted Signing: si attiva da sola quando nel repository ci sono i segreti `AZURE_*`.

## Sviluppo

```
cargo test
cargo test -- --ignored collaudo_ --test-threads=1   # collaudo dell'interfaccia (vedi CONTRIBUTING.md)
cargo build --release          # su Windows: target/release/scovo.exe
scovo.exe --self-test          # prova rapida senza finestra (codice di uscita 0 = tutto a posto)
SCOVO_ROOT=~/cartella cargo run   # su Linux, solo per lo sviluppo dell'interfaccia
```

Ogni modifica viene provata su Windows x64 e su un vero PC Windows ARM64 (runner `windows-11-arm` di GitHub), e il job `collaudo` prova l'interfaccia con clic e tasti simulati, voce per voce della scheda di collaudo, con uno screenshot per schermata. Rilascio: aggiorna la versione in `Cargo.toml` e `installer/Cargo.toml` e in [CHANGELOG.md](CHANGELOG.md), unisci su `main`, poi Actions › build › **Run workflow** con la casella *publish*: la release `vX.Y.Z` viene creata con installer, zip portatile, exe e hash per x64 e ARM64. I modelli per winget sono in [packaging/winget](packaging/winget).

## Licenza

MIT, vedi [LICENSE](LICENSE). © 2026 Kushniriuk D.
