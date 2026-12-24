# 0022: Uma tarefa supervisora por host

**Contexto.** Terminal, SFTP, túneis e bancos dividem a conexão, que pode cair e voltar.

**Decisão.** Cada `host_id` tem uma tarefa que abre, vigia e reabre a sessão, com backoff exponencial de 0,5 a 30 s e
metade do intervalo sorteada. `SshConnection` aponta para o host e não para a sessão, então cada canal novo sai na sessão
atual. Só erros de rede são repetidos: falha de autenticação ou de chave encerra. O backoff só zera se a sessão
durou 30 s.

**Consequências.**
- Um fluxo aberto não sobrevive à queda: termina com `ConnectionReset`, nunca com um EOF que pareça sucesso.
- Os jump hosts pertencem à conexão e não são compartilhados com o pool.
- Não há fechamento por ociosidade: a conexão dura até `disconnect`.
