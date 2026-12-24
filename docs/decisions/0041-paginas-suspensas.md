# 0041: Páginas suspendem o fluxo

**Contexto.** Reexecutar com `LIMIT/OFFSET` muda o resultado e não serve a qualquer SQL; guardar tudo estoura a memória.

**Decisões**
- Ao encher a página, a leitura do fluxo para. `PageEnd` só é emitido quando existe mesmo outra linha.
- Uma nova operação na aba encerra o resultado parado. Ele também expira: 10 min, ou 60 s no SQLite, em que bloqueia
  outros gravadores.
- No Postgres, dentro de uma transação, usa-se `DECLARE CURSOR` + `FETCH`: encerrar um `SELECT` por cancelamento
  abortaria a transação do usuário.
- Em scripts, só a última instrução espera a próxima página; as anteriores são cortadas na primeira.

**Consequência.** Um resultado parado segura snapshot e locks no servidor até ser retomado, encerrado ou expirar.
