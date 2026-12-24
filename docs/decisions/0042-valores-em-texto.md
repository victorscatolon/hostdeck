# 0042: Valores no texto do servidor

**Contexto.** Decodificar para tipos do Rust perde precisão ou falha (BIGINT UNSIGNED, DECIMAL longo, `infinity`, datas zero).

**Decisões**
- `raw_sql` usa o protocolo de texto e as células são os bytes do servidor. Binário vira `0x..`; bytes que não são UTF-8
  também, sem derrubar a query.
- Exceção: o MySQL arredonda FLOAT no texto (16777217 vira 16777200). SELECTs puros com coluna FLOAT vão pelo protocolo
  binário e são formatados aqui.
- No SQLite o tipo é de cada valor. NULL é testado antes: o `sqlx` devolve o tipo declarado da coluna e leria 0.
- Tipos do Postgres que o `sqlx` não conhece têm o nome buscado pela conexão auxiliar.

**Consequência.** Em consultas com FLOAT, zeros finais da fração de DATETIME/TIME são omitidos (o valor é o mesmo).
