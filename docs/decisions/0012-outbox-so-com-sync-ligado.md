# 0012: outbox só com sync ligado

**Contexto.** Registrar pendências sem haver destino faria a outbox crescer para sempre.

**Decisão.** A outbox só recebe alterações enquanto há um repositório vinculado, na mesma transação da edição. Ao
vincular (configurar, entrar, migrar ou trocar a chave), todo o estado sincronizável é enfileirado.

**Consequência.** Um único mecanismo cobre a primeira carga, a migração e o retorno de um dispositivo. O custo é
reenviar tudo nesses momentos, o que é raro e inofensivo.
