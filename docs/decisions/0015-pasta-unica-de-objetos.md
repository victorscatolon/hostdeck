# 0015: objetos em uma pasta só

**Contexto.** Subpastas têm custo e semântica diferentes em SFTP, WebDAV e Google Drive.

**Decisão.** Nomes planos; o "prefixo do dispositivo" é o começo do nome. Toda sincronização começa listando a
pasta uma vez.

**Consequência.** Provedores mínimos (criar, ler, listar, apagar). A compactação mantém a lista pequena.
