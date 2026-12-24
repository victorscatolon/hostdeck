# 0043: Léxico próprio e análise conservadora

**Contexto.** Dividir scripts e achar instruções perigosas exige ler o texto como o servidor. O `sqlparser` diverge em
escapes, comentários aninhados e `/*! ... */`, e não aceita todo SQL válido.

**Decisões**
- Um léxico pequeno segue as regras de cada banco, inclusive `sql_mode` e `standard_conforming_strings` da sessão.
- O `sqlparser` recebe o texto já sem comentários e com literais neutros. O que ele não entende passa por uma leitura
  de tokens; o que sobra é `unparsed`, que exige confirmação só em produção.
- WHERE constante, ou que não depende da linha, conta como ausente.
- Se o próprio script muda o léxico (`SET sql_mode`), as instruções seguintes são reanalisadas na hora.

**Consequência.** Pode haver confirmação a mais. DML escondido em funções e procedures chamadas não é visto.
