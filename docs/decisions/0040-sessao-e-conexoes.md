# 0040: Sessão de banco com conexão dedicada e outra auxiliar

**Contexto.** Transações, `SET` e tabelas temporárias pertencem à conexão; a árvore e o cancelamento não podem
esperar a query do usuário.

**Decisões**
- Cada aba tem uma conexão só do usuário e outra, aberta quando necessária, para catálogo e cancelamento.
- Cancelar é pedir ao servidor (`KILL QUERY`, `pg_cancel_backend`, `progress_handler` no SQLite) e esperar o fluxo
  terminar. O pedido é repetido a cada 500 ms: um que chegue antes da instrução é ignorado pelo servidor.
- Conexão perdida vira erro `network` e a próxima execução abre outra. Se havia estado de sessão e a perda só é
  notada depois de ociosa, a primeira execução falha com o aviso, em vez de rodar fora da transação esperada.

**Consequência.** Duas conexões por aba no servidor. Interromper por `pg_cancel_backend` depende de falar com o mesmo
servidor: atrás de um pgbouncer pode não funcionar, e então a conexão é descartada.
