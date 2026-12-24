# 0047: Exportação e importação

**Decisões**
- Exportar grava em um temporário ao lado do destino e só troca no fim; falha ou cancelamento não toca no arquivo anterior.
- CSV: NULL é campo vazio e texto vazio é `""`. Na importação, campo entre aspas nunca é NULL, como no `COPY`.
- JSON: BIGINT, DECIMAL, `NaN` e JSON com números de mais de 15 dígitos saem como texto.
- Importar usa INSERTs em lote em uma única transação. Se um lote falha, as linhas dele são repetidas uma a uma para
  informar a linha do arquivo.

**Consequência.** Importar é mais lento que `COPY`/`LOAD DATA`, mas é igual nos três bancos e não exige privilégio.
