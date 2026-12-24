# 0001: Fundação

**Contexto.** O plano pede fases com aprovação, mas termina pedindo o desenvolvimento completo, com agentes em
paralelo e sem parar. Vale a instrução final: as pausas viram registros nesta pasta.

**Decisões**
- `ts-rs` em vez de `specta`: o `specta` 2 segue em release candidate; o `ts-rs` 12 é estável.
- Entidades são registros JSON cifrados, com um relógio HLC por campo. O mesmo formato serve ao armazenamento
  local e ao merge do sync, e o arquivo SQLite não expõe nomes nem IPs. Custo: a busca é feita em memória.
- Todo o SQLite passa pelo `sqlx`, para não haver duas cópias do `libsqlite3`.
- TypeScript 6.0: o `typescript-eslint` atual ainda não aceita o 7.
- O MinIO dos testes vem de `cgr.dev/chainguard/minio`: o projeto deixou de publicar imagens abertas no Docker Hub e no Quay.
