# Desempenho medido

Build de release em 2026-12-24. Windows 11, Ryzen 7 9800X3D, 32 GB, GeForce RTX 4060, WebView2 159. A máquina estava em uso por
outros processos. Repita com `dev/e2e.mjs`.

| Métrica | Meta | Medido | |
|---|---|---|---|
| Abertura até a tela utilizável | < 1 s | 0,44 a 0,73 s; 1,2 s com a máquina carregada | atingida em condições normais |
| Primeira abertura com perfil novo da WebView | < 1 s | 0,6 a 2,2 s | **nem sempre atingida** |
| Memória ociosa, com a WebView | < 200 MB | 82 a 94 MB (7 processos) | atingida |
| Instalador | < 20 MB | 12,6 MB | atingida |
| Rolagem da grade, 100 mil linhas | 60 fps | 117 a 213 fps; p99 de 5,6 a 80 ms | atingida; veja abaixo |
| CPU ociosa | perto de 0% | 0,2 a 1,6% de um núcleo | atingida |

- **Engasgos na grade.** Em algumas rodadas, 5 a 9% dos quadros passaram de 18 ms; em outras, no máximo 1 em mil. O trace de uma
  rodada boa não mostra trabalho longo do app, e nas ruins não houve tarefa longa. A causa provável é a disputa por CPU e GPU com
  outros programas, mas nenhuma rodada ruim foi capturada em trace. `TRACE=arquivo.json` em `dev/e2e.mjs` grava um.
- Com as 100 mil linhas carregadas o app usa de 180 a 330 MB. A carga levou de 0,8 a 1,4 s.
- 20 MB de saída no terminal (WebGL): 2 a 6 s, conforme a carga da máquina.
- Bancos, 1 milhão de linhas (cerca de 200 MB) com pico de 18 MB no processo: leitura de 218 mil (PostgreSQL), 432 mil
  (MySQL) e 766 mil linhas/s (SQLite). Importar CSV fica em 18 a 19 mil linhas/s em PostgreSQL e MySQL.

WKWebView (macOS) e WebKitGTK (Linux) ainda não foram medidos.
