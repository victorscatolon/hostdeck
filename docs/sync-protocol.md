# Protocolo de sincronização (formato 1)

Implementado em `crates/sync` (motor e provedores), `crates/store` (merge, outbox, cursores) e
`crates/vault` (cifra). O provedor é só um depósito de objetos: não executa lógica nem precisa de lock.

## Objetos

Tudo fica em uma única pasta, sem subpastas. Os nomes só têm identificadores aleatórios (16 dígitos
hexadecimais) e contadores.

| Nome | Conteúdo |
|---|---|
| `meta-<geração>-<id>` | Metadados do repositório (JSON em claro). Vale o maior nome que estiver inteiro |
| `<época>-<stream>-l-<seq>` | Item do log: um lote de alterações |
| `<época>-<stream>-s-<seq>-<id>-<parte>-<total>` | Snapshot do próprio log até `seq` |
| `<época>-<stream>-i-<n>` | Nome, plataforma, id e última atividade do dispositivo |
| `<época>-<stream>-r-<stream alvo>` | Marca: o stream alvo foi removido |

- **Época**: muda junto com a chave de sync e ao trocar de provedor.
- **Stream**: prefixo em que só um dispositivo escreve. É novo a cada entrada no repositório. A única
  exceção à regra é apagar o stream de um dispositivo removido.

### Formato binário

`"HDK" | versão | leitor mínimo | nonce (24) | texto cifrado e tag`

O conteúdo é JSON comprimido (zlib) e cifrado com XChaCha20-Poly1305 pela chave de sync. O cabeçalho e o
**nome do objeto** são dados autenticados: um objeto não pode ser trocado por outro.

### Metadados e chave

A chave de sync é aleatória. Nos metadados ela aparece cifrada por uma chave auxiliar, que por sua vez
está cifrada pela chave derivada da senha mestra (Argon2id; parâmetros e sal no próprio objeto). A chave
de dados do cofre local nunca é publicada. Há ainda uma prova cifrada pela chave de sync, para quem já
está dentro detectar metadados forjados.

Quando a senha mestra muda, o próximo sync publica metadados novos e apaga os anteriores. Para entrar em
outro dispositivo vale a senha do último que a publicou.

## Alterações e merge

Cada alteração traz `kind`, `id`, os campos mudados (`valor`, instante HLC e vetor de versões do autor) e,
se for o caso, um tombstone.

- Por campo de primeiro nível vence o maior HLC `(ms, contador, dispositivo)`.
- O registro existe se algum campo for mais novo que o tombstone. Nesse caso volta inteiro, porque os
  campos antigos continuam guardados (cifrados) sob o tombstone. Segredos são exceção: o valor é apagado.
- O merge é idempotente, comutativo e associativo.
- O **vetor de versões** diz o que o autor já tinha visto. Se o vencedor não conhecia o perdedor e os
  valores diferem, a versão perdedora vira um conflito local, restaurável. O vetor não influi em quem vence.
- Relógio errado não impede a convergência. Um dispositivo adiantado vence edições concorrentes até que os
  outros sincronizem com ele; daí em diante, os relógios deles passam a partir desse instante.

## Uma sincronização

1. Lista os objetos e confere os metadados. Época diferente, repositório movido ou remoção deste
   dispositivo param aqui, sem escrever nada.
2. Se alguém escreveu no próprio stream (banco copiado para outra máquina), adota identidade e stream novos.
3. Publica senha trocada e dados do dispositivo (no máximo uma vez por hora).
4. **Recebe** cada stream: snapshot, só se o log não alcançar o cursor, e log até a primeira lacuna. Os
   dados e o cursor são gravados na mesma transação.
5. **Envia** a outbox em lotes. Cada lote é cifrado e salvo no banco antes do envio, e a nova tentativa
   manda os mesmos bytes. Se já houver algo no nome: igual conta como enviado, truncado é regravado e outro
   conteúdo válido indica identidade duplicada.
6. Termina remoções pendentes, apaga épocas antigas e, com 64 itens no log, compacta.

Todo passo pode ser interrompido e repetido. Um objeto danificado bloqueia só o próprio stream; o resto
sincroniza e o erro `Corrupted` aparece no fim.

## Compactação

O dono combina o que **ele** publicou em um snapshot e só depois apaga o log correspondente. Não depende do
estado dos outros: quem ficou offline lê o snapshot no lugar dos itens que perdeu, e reaplicá-lo é
inofensivo. Se os objetos sumirem no meio de uma leitura, o leitor refaz a lista. Snapshot incompleto ou
danificado é ignorado.

## Entrar, migrar, remover e trocar a chave

- **Entrar ou configurar**: zera cursores e outbox e enfileira todo o estado sincronizável. Reenviar é
  inofensivo e garante que nada pendente se perca em nenhum dos casos abaixo.
- **Migrar**: sincroniza com o provedor atual, cria o repositório no novo e marca o antigo como movido. Os
  objetos antigos ficam lá, cifrados; apagá-los é decisão do usuário. Os outros dispositivos recebem
  `syncMoved` e precisam entrar no novo endereço.
- **Remover dispositivo**: grava a marca, republica no próprio stream o que o removido tinha publicado e
  apaga os objetos dele. O removido recebe `syncDeviceRemoved`. Ele mantém o que já baixou **e a chave**.
- **Trocar a chave**: salva a chave nova no banco, publica os metadados da nova época, reenvia o estado e
  apaga a época antiga. Os outros recebem `syncKeyRotated` e entram de novo com a senha.

## Versões

- `leitor mínimo` só sobe quando a semântica muda. Um cliente que não o alcança para com `NewerFormat`, sem
  mover cursores nem escrever.
- Campos e tipos de registro desconhecidos são guardados, reenviados e compactados sem perda, inclusive
  dentro de objetos aninhados.
- Tipos de objeto desconhecidos são ignorados e nunca apagados.

## Segredos

Desligados por padrão; a opção é de cada dispositivo e controla o que ele **envia**. Ao ligar, os segredos
existentes são enfileirados. Segredos recebidos são sempre aplicados. Desligar não apaga os já enviados:
para isso, desligue em todos e troque a chave.

`workspace`, `knownHost` e `syncConfig` nunca são enviados, e são recusados se chegarem.

## O que o provedor consegue ver

Quantidade e tamanho dos objetos, horários, número de dispositivos e as mudanças de época. Ele também pode
apagar ou esconder objetos: uma lacuna no log detém aquele stream, mas a omissão dos itens mais recentes não
é detectável.
