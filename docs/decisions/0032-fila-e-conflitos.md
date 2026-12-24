# 0032. Fila, paralelismo e conflitos

**Decisão.**
- O paralelismo configurável conta tarefas. Dentro de uma pasta, até 32 arquivos ficam abertos (2 se
  grandes), dividindo a mesma janela de memória, para compensar a latência.
- Conflitos são perguntados logo após o levantamento, antes de copiar. "Aplicar a todos" vale para a tarefa e
  para as demais da mesma chamada de `enqueue`.
- Um arquivo com erro não interrompe a pasta: a tarefa termina em `Failed` com o resumo, e `retry` repete só o
  que faltou. Queda de conexão tem novas tentativas automáticas.
- Links para arquivo são copiados como arquivo. Links para pasta e arquivos especiais não são copiados: a
  tarefa termina em `Done` com um aviso em `error` (`Unsupported`).
- Assinantes puxam as mudanças por número de revisão, no máximo a cada 200 ms. Um assinante lento recebe só o
  estado mais recente, sem acumular fila.
