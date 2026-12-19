# Novità di Scovo

Tutte le versioni pubblicate, dalla più recente. I numeri tra parentesi sono le pull request su GitHub. Gli exe si scaricano dalle [release](https://github.com/dimakushniriuk-art/profind/releases).

## 1.3.3 (19/12/2026)

Collaudo automatico: l'interfaccia viene provata da sola, come farebbe una persona, a ogni modifica.

- **Collaudo automatico** su Windows (GitHub Actions, job «collaudo»): Scovo gira senza finestra, con clic, tasti e scrittura simulati, e controlla una per una le voci della scheda di collaudo (ricerca, sintassi, linguaggio naturale, calcolatrice, filtri, ordine, ricerche recenti e salvate, menu del tasto destro, rinomina e Ctrl+Z, eliminazione sicura, anteprime di testo, codice, CSV, PDF, e-mail, RTF, immagini enormi, archivi e cartelle, strumenti, impostazioni, temi, colori, larghezze della finestra, schede, lingua inglese, chiusura anomala). Prova anche le parti di Windows (appunti, cestino, Copia in/Sposta in, ZIP, avvio con Windows, menu di Esplora file, file .scovo, motore PDF, icone) e l'exe vero avviato due volte. Per ogni schermata salva uno screenshot e segnala quelle cambiate rispetto all'ultima versione.
- Corretto: nel primo avvio, «Scelgo io le cartelle» non permetteva di scrivere il percorso a mano: la tastiera tornava sempre alla casella di ricerca.
- Corretto: con due file selezionati e la finestra stretta, il pulsante **Confronta** finiva sotto «…» e «×» e non si poteva cliccare. Ora i pulsanti che non ci stanno vanno nel menu «…».
- Corretto: in inglese i nomi dei tasti restavano in italiano (Invio, Canc, Spazio, Pag↑, clic, Frecce…) nel menu del tasto destro, nella riga dei tasti utili, nella guida F1, nelle azioni Ctrl+K e nel riquadro di Ctrl tenuto premuto.
- Corretto: nell'anteprima di un PDF, arrivati in fondo il contatore indicava la penultima pagina invece dell'ultima, quando l'ultima pagina era più corta del pannello.
- Corretto: dopo aver visto l'anteprima di un PDF, alla chiusura Scovo poteva terminare con un errore di Windows (0xc000000d). Le pagine del PDF ora si disegnano in un thread a parte che si chiude subito dopo.

## 1.3.2 (18/12/2026)

Stabilità: controllo di tutto il codice alla ricerca di cose che possono far chiudere Scovo.

- Corretto: scrivere nella ricerca frasi come «ultimi 300000 anni» o «last 999999999999 days» chiudeva Scovo. Ora una data impossibile viene semplicemente ignorata.
- Corretto: un PDF con pagine molto lunghe (scontrini, pagine web salvate come PDF, disegni a rotolo) o un'immagine enorme poteva chiudere Scovo nell'anteprima, perché superava la misura massima che la scheda grafica accetta. Ora l'immagine viene rimpicciolita prima. Vale anche per miniature, icone e video.
- Corretto: un file RTF (o un'e-mail .msg con testo RTF) con una barra rovesciata prima di una lettera accentata bloccava l'anteprima per il resto della sessione e fermava l'indicizzazione del contenuto.
- Un file danneggiato che manda in errore un lettore (PDF, Office, e-mail, archivi, font, modelli 3D…) ora fa solo mancare l'anteprima o il testo di quel file: prima poteva fermare per sempre le anteprime o l'indice del contenuto fino al riavvio.
- L'indice del contenuto, la ricerca per significato e quella per foto non restano più «occupati» per sempre dopo un errore: cambiare le impostazioni non si blocca più in attesa.
- Corretto: la ricerca di foto simili poteva fermarsi con percorsi che contengono lettere non latine (es. cirillico, giapponese).
- La calcolatrice ignora le righe lunghissime incollate nella ricerca (prima poteva esaurire la memoria di lavoro e chiudere Scovo).
- File di indice danneggiati non possono più chiedere una quantità enorme di memoria all'avvio.
- Nuovi test automatici che provano migliaia di ricerche strane e file danneggiati.

## 1.3.1 (17/12/2026)

- Copiare il testo dall'anteprima: selezione con il mouse e **Ctrl+C**, **Ctrl+A** per selezionare tutto (con il puntatore sull'anteprima), tasto destro con **Copia**, **Seleziona tutto** e **Copia tutto il testo**. Vale per testo, codice, file di configurazione, Markdown e tabelle (CSV, Excel, Access); per PDF e documenti Office "Copia tutto il testo" legge il testo del file.
- Corretto: Scovo non scriveva negli appunti di Windows (mancava il collegamento agli appunti), quindi anche "Copia percorso" e "Copia il testo del file" non funzionavano fuori da Scovo. Ora funziona anche incollare nella casella di ricerca testo copiato da altri programmi.
- Ctrl+C con del testo selezionato copia quel testo e non più il percorso del file. (#55)
- Anteprima delle e-mail Outlook (.msg): intestazione con **Da**, **A**, **Cc**, **Data** e **Oggetto**, poi il testo del messaggio e gli allegati.
- Il testo compare anche nei messaggi salvati solo in HTML o in RTF (prima l'anteprima restava vuota) e nei messaggi allegati a un altro messaggio.
- Lettere accentate e € corrette nei messaggi con testo a 8 bit; mittente con l'indirizzo e-mail vero invece del codice interno di Exchange; niente più righe vuote doppie; le immagini nascoste nella firma non sono più elencate come allegati.
- **Ricerche recenti**: freccia ▾ a destra nella barra di ricerca (o Alt+↓). Mostra le ultime 10 e, con **Mostra tutte**, fino a 100. Un clic rimette la ricerca nella casella; × toglie una voce, **Cancella cronologia** le toglie tutte.
- La cronologia ora ricorda anche le ricerche lasciate nella casella per 2 secondi, non solo quelle da cui si è aperto un file. Se si continua a scrivere la stessa parola ("rel" → "relazione") resta solo quella completa. (#51)
- Vetro: Mica e Acrylic ora coprono tutta la finestra su Windows 11 (prima l'effetto restava nella cornice, che Scovo non ha).
- Impostazioni > Aspetto > Vetro: spostare il cursore riaccende il vetro anche se «Riduci trasparenza» era acceso; una nota spiega perché il vetro è spento.
- Se gli effetti di trasparenza di Windows sono disattivati, Scovo lo dice e offre il pulsante per aprire le impostazioni di Windows.
- Con lo sfondo pieno Scovo non chiede più a Windows di sfocare lo sfondo. (#56)

## 1.3.0 (17/12/2026, non ancora pubblicata, comprende la 1.2.4)

- **Archivi come cartelle**: nel pannello di destra un clic su un archivio ZIP, 7z, RAR o TAR (anche .tar.gz, .tgz, .tar.bz2, .tar.xz, .tar.zst, e singoli .gz/.bz2/.xz/.zst) lo apre come una cartella. Si entra nelle sottocartelle, ‹ Indietro, Avanti, Su e il percorso funzionano come per le cartelle normali; un clic su un file ne mostra l'anteprima, il doppio clic o Apri lo apre con il suo programma. Anche un archivio dentro un altro archivio si apre. Il file viene copiato da solo nella cartella temporanea `Scovo-archivi`, le copie si cancellano dopo un giorno.
- Limiti: niente file protetti da password, niente RAR con la compressione nuova di WinRAR 7 o RAR 1.5-2.x, niente ISO/IMG/DMG. Dentro un archivio non si spostano file trascinandoli.

## 1.2.4 (17/12/2026)

- Larghezza della finestra: Scovo non si blocca più ("Non risponde") cambiando la larghezza, né trascinando i bordi né con il cursore in Impostazioni > Aspetto. Trascinando i bordi la posizione del mouse ora viene letta da Windows; il cursore delle impostazioni applica la larghezza quando lo si rilascia.

## 1.2.3 (17/12/2026, compresa nella 1.2.4)

- Filtri: tutti i tipi sono visibili come icone sotto la ricerca, senza il pulsante "…" che nascondeva gli altri. Se la finestra è stretta le icone vanno a capo su più righe. Con i nomi attivi, quelli lunghi usano un carattere più piccolo per stare nell'icona.
- Aggiornamenti e info: il pulsante **Aggiorna ora** è sempre visibile. Resta grigio finché non esce una versione nuova, poi si attiva; niente si installa senza il clic. (#54)

## 1.2.2 (16/12/2026)

- Barra del titolo: l'icona vera di Scovo (prima era tagliata) e spaziature regolari tra icona, nome, versione, schede e pulsanti.
- Impostazioni: la freccia indietro c'è anche nella pagina principale e riporta alla ricerca. Esc, Alt+← e il tasto Indietro del mouse fanno lo stesso.
- Aggiornamenti e info: pulsante **Cerca aggiornamenti**; se c'è una versione nuova compare **Aggiorna ora**. Niente si installa senza il clic. (#48)

## 1.2.1 (16/12/2026, compresa nella 1.2.2)

- Ridimensionare o spostare la finestra non blocca più l'interfaccia: Windows lo fa in un thread a parte.
- Anteprima dei documenti Office: niente più testo semplice prima delle pagine, al suo posto "Preparo l'anteprima…".
- Navigazione nelle cartelle: pulsante "‹ Indietro" con il nome della cartella, Esc, Alt+← e tasto Indietro del mouse. (#47)

## 1.2.0 (16/12/2026)

- Esplora file nel pannello di destra: percorso cliccabile, Indietro/Avanti, griglia di icone, ordinamento, trascinamento per spostare.
- Disegni DXF: livelli con i loro colori, attivabili uno per uno, misure e quote.
- Ctrl+F dentro l'anteprima, F11 per l'anteprima a schermo intero.
- Cartelle di rete: prima l'elenco salvato, poi l'aggiornamento ogni 10 minuti.
- Schede di ricerca nella barra del titolo (Ctrl+N, Ctrl+W, Ctrl+Tab).
- Dopo un crash: messaggio al riavvio e segnalazione su GitHub con un clic. (#45)
- Nessun avviso di clippy e 4 correzioni. (#46)

## 1.1.0 (16/12/2026, compresa nella 1.2.0)

- Pagina iniziale con i file aperti di recente.
- Barra del titolo come Windows: icona, nome, versione, metà schermo, schermo intero, chiudi.
- X per svuotare la ricerca.
- Anteprima impaginata per Word, Excel, PowerPoint e OpenDocument (tramite Office o LibreOffice, se presenti).
- Anteprima di disegni DXF e DWG.
- "Mostra nella cartella" apre la cartella giusta con il file selezionato.
- Vetro trasparente come sfondo predefinito. (#44)

## 1.0.0 (16/12/2026)

- Installer guidato (Scovo-Setup), disinstallazione da Impostazioni di Windows e versione portatile in zip. (#41)
- Ricerche senza risultati più veloci, confronto con Everything nel README. (#39)
- Manuale utente PDF e documentazione tecnica. (#40)
- Pubblicazione con un clic, senza scrivere la versione. (#42, #43)

## 0.2.9 (16/12/2026)

- Filtri: "Tutti" in prima posizione, icone piccole, nomi facoltativi; larghezza della finestra ricordata. (#30)
- Impostazioni stile iPhone, 9 pagine a blocchi. (#31)
- Filtri come etichette, pagina iniziale, aiuto quando non trova niente. (#32)
- Frase trovata nei risultati, impara dalle scelte, vista a colonne. (#33)
- Integrazione con Windows: finestre Apri/Salva, "Cerca con Scovo qui", Mica. (#34)
- Ctrl+K, raccolta temporanea, copia testo, riassunto. (#35)
- Ricerche sorvegliate, cronologia, tempo reale su exFAT/FAT, EPUB/RTF/HTML/MD. (#36)
- Ricerche di prova e confronto con Everything. (#37)
- Pagina "Cartelle di ricerca", scelta al primo avvio, esporta/importa elenco. (#38)

## 0.2.0 (15/12/2026)

Prima versione pubblica.

- Ricerca istantanea per nome (MFT di NTFS e journal USN), interfaccia in vetro, doppio Ctrl. (#1, #6)
- Ricerca nel contenuto, OCR facoltativo, ricerca per significato con IA locale facoltativa. (#9, #10)
- Uso da chiavetta USB, indice per ogni PC. (#11, #18)
- Layout stile iPhone, icone di sistema, anteprima a destra con zoom. (#13, #14)
- Indice salvato, file frequenti in cima, copia/sposta. (#15)
- Suggerimenti, ricerche salvate, calcolatrice, comandi. (#16)
- Selezione multipla, ZIP, preferiti ed etichette, duplicati. (#17)
- Niente UAC a ogni avvio, trascinamento, accessibilità. (#19)
- Linguaggio naturale, date in parole, operatori. (#20)
- Anteprime ricche: codice, Markdown, tabelle, SVG, font, 3D, audio e video. (#21)
- Ctrl+Z, rinomina in blocco, terminale. (#22)
- Regole automatiche, pulizia dei Download, raccolte. (#23)
- Accento, contrasto, griglia, animazioni. (#24)
- Cartelle private, cancellazione sicura. (#25)
- Salute dell'indice e test di prestazioni. (#26)
- Ricerca nelle foto per contenuto, Trova simili. (#27)
- Plugin in Rust, cloud e NAS, aggiornamento sulla chiavetta, ARM64. (#28, #29)
