# Manifest winget

Modelli per pubblicare ProFind su winget (`winget install KushniriukD.ProFind`).

Per ogni rilascio:
1. Aggiorna `PackageVersion` e gli URL alla nuova versione nei tre file.
2. Copia gli hash dai file `.sha256` allegati al rilascio GitHub in `InstallerSha256`.
3. Verifica con `winget validate --manifest packaging/winget` e prova con `winget install --manifest packaging/winget`.
4. Apri una pull request su [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) in `manifests/k/KushniriukD/ProFind/<versione>/` (oppure usa `wingetcreate update`).

Prima del primo rilascio conviene inviare gli exe a Microsoft Defender
(https://www.microsoft.com/wdsi/filesubmission) per evitare falsi positivi di SmartScreen.
