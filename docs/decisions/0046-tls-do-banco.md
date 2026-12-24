# 0046: TLS do banco através de túnel

**Contexto.** Com túnel, o endereço é 127.0.0.1 e o certificado é do servidor real.

**Decisões**
- O nome verificado é `server_name`; a conexão continua indo para o endereço do túnel.
- `verifyCa` sem arquivo de CA é recusado: aceitaria qualquer certificado público para qualquer nome.
- Dump e restauração repetem o modo escolhido nas ferramentas. Onde o cliente do MariaDB não separa CA de nome, ele
  verifica os dois.

**Consequência.** O `sqlx` soma as CAs públicas à informada; com `verifyCa` e CA própria, um certificado público também
passa. Quem precisa de garantia usa `verifyFull`.
