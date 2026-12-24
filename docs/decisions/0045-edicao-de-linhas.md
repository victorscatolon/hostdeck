# 0045: Edição de linhas

**Contexto.** Uma edição não pode atingir outra linha nem ser aplicada pela metade.

**Decisões**
- Editável só quando um SELECT simples de uma tabela traz a chave primária ou única não nula, e as colunas são elas mesmas.
- A prévia é o próprio SQL executado. Cada comando precisa afetar 1 linha; senão tudo é desfeito. No MySQL vale a contagem
  de linhas encontradas, então gravar o valor atual conta 1.
- Dentro de uma transação do usuário, usa-se um savepoint, e o COMMIT continua sendo dele.
- No MySQL o modo estrito é ligado durante a edição: valor longo demais é erro, não corte.

**Consequência.** Duas sessões que editam a mesma célula não se detectam (vale a última); só linha removida ou com a
chave alterada vira conflito. Tabelas sem transação (MyISAM) aceitam uma mudança por vez.
