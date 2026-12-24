# Desempenho medido

Build de release em 2026-12-24. Windows 11, Ryzen 7 9800X3D, 32 GB, GeForce RTX 4060, WebView2 159. A máquina estava em uso por
outros processos. Repita com `dev/e2e.mjs`.

| Métrica | Meta | Medido | |
|---|---|---|---|
| Abertura até a tela utilizável | < 1 s | 0,44 a 0,73 s | atingida |
| Primeira abertura com perfil novo da WebView | < 1 s | 0,6 a 2,2 s | **nem sempre atingida** |
| Memória ociosa, com a WebView | < 200 MB | 82 a 93 MB (7 processos) | atingida |
| Instalador | < 20 MB | 12,6 MB | atingida |
| Rolagem da grade, 100 mil linhas | 60 fps | 119 fps em média; p99 de 80 ms, 33 de 600 quadros acima de 18 ms | **média atingida, com engasgos** |
| CPU ociosa | perto de 0% | 1,0 a 1,6% de um núcleo (cerca de 0,1% da CPU) | atingida |

- Com as 100 mil linhas carregadas o app usa 265 MB. A carga levou 0,8 s.
- 20 MB de saída no terminal (WebGL): 2 a 3 s.
- Bancos, 1 milhão de linhas (cerca de 200 MB) com pico de 18 MB no processo: leitura de 218 mil (PostgreSQL), 432 mil
  (MySQL) e 766 mil linhas/s (SQLite). Importar CSV fica em 18 a 19 mil linhas/s em PostgreSQL e MySQL.

WKWebView (macOS) e WebKitGTK (Linux) ainda não foram medidos.
