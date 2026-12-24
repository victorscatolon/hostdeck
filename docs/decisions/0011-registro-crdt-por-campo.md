# 0011: registro como CRDT por campo, com vetor de versões

**Contexto.** O merge deve independer da ordem de entrega, e só edições realmente concorrentes devem gerar
conflito. `core::sync::Op` não traz informação causal e usa um enum fechado para o tipo.

**Decisão.** `store::Change` substitui `Op` no banco e no sync: cada campo tem valor, HLC e o vetor de versões do
autor, e o tipo é texto. O vetor só classifica conflitos. Excluir mantém os campos sob o tombstone, exceto em
segredos.

**Consequência.** Uma edição concorrente mais nova que a exclusão traz o registro de volta completo, e não um host
sem endereço. O conteúdo excluído continua cifrado no banco e no storage. Tipos e campos de versões futuras
atravessam versões antigas. A lista de conflitos é local a cada dispositivo.
