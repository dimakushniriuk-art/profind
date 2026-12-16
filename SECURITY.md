# Sicurezza

## Versioni supportate

Ricevono correzioni di sicurezza solo l'ultima versione pubblicata e il ramo `main`. Aggiorna da Impostazioni › Aggiornamenti e info › **Cerca aggiornamenti**.

## Segnalare una vulnerabilità

Non aprire una issue pubblica. Usa la segnalazione privata di GitHub: scheda **Security** del repository › **Report a vulnerability**.

Indica la versione di Scovo, la versione di Windows, i passi per riprodurre e cosa può fare chi sfrutta il problema. Riceverai una risposta appena possibile; Scovo è un progetto personale, quindi non ci sono tempi garantiti.

## Cosa fa Scovo per proteggerti

- Nessuna telemetria: niente lascia il PC, a parte il controllo degli aggiornamenti (disattivabile) e i download che chiedi tu (modelli IA facoltativi).
- Gli aggiornamenti vengono scaricati da GitHub e controllati con l'hash SHA-256 pubblicato nella release prima di sostituire l'exe; la versione precedente resta per tornare indietro.
- Scovo gira come utente normale. Solo l'aiutante per l'indice veloce (lettura della MFT) chiede i permessi di amministratore, una volta, ed è un'attività pianificata di Windows.
- I plugin sono moduli WebAssembly senza accesso a file, rete o sistema: ricevono solo il testo che Scovo passa loro.
- Le cartelle private restano fuori da risultati, contenuto e anteprime finché non le sblocchi con Windows Hello o un PIN (salvato solo come hash lento con sale); si richiudono dopo 5 minuti.

Gli exe non sono ancora firmati digitalmente: scaricali solo dalle [release ufficiali](https://github.com/dimakushniriuk-art/profind/releases) e confronta l'hash `.sha256` se hai dubbi.
