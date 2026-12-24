# 0024: Terminal local com `portable-pty`

**Contexto.** O terminal local deve ter a mesma interface do SSH, e não existe no mobile.

**Decisão.** `portable-pty` 0.9 atrás da feature `local-terminal`, ligada por padrão. A API é bloqueante: cada terminal usa
três threads (leitura, escrita e espera pelo fim).

**Consequências.**
- No Windows, o ConPTY só começa depois que o emulador responde à consulta de cursor (`ESC[6n`). O xterm.js responde
  sozinho, desde que a entrada já esteja ligada quando a saída chega.
- "Ignorar Ctrl+C" é herdado no Windows. Se o app for lançado por um processo assim (alguns scripts e agentes), os shells
  locais ignoram Ctrl+C. Aberto pelo Explorer, funciona. Religar exige FFI `unsafe`, vetado no workspace.
- Ainda no Windows, um comando disparado menos de ~80 ms antes de fechar o terminal sobreviveu em cerca de 4% das
  tentativas (7 em 160). Eliminar isso exige um Job Object, também com `unsafe`. Encerrar a árvore por `taskkill /T`
  foi descartado porque fecharia programas gráficos abertos pelo terminal.
