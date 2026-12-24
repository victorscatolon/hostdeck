# 0048: Dump e restauração com as ferramentas do banco

**Decisões**
- Com host SSH, a ferramenta roda no servidor; sem ele, a instalada no computador.
- Segredos nunca vão em argumentos: no servidor chegam pela entrada padrão, para um arquivo de opções 0600 em pasta
  temporária apagada por `trap` (MySQL) ou para o ambiente do processo (Postgres). Localmente vale o mesmo.
- Restaurar no Postgres é tudo ou nada: `BEGIN` e `COMMIT` são enviados por nós, e uma queda desfaz.
- No MySQL o DDL confirma sozinho, então cancelar deixa o que já entrou. Uma conexão que cai no meio de uma instrução não
  executa o pedaço recebido: o script remoto acrescenta texto inválido ao fim.
- SQLite: `VACUUM INTO` nos dois sentidos. Restaurar exige que ninguém use o arquivo, para não herdar um `-wal`.

**Consequência.** Um dump é código executado pelo cliente: só se deve restaurar arquivo de origem confiável.
