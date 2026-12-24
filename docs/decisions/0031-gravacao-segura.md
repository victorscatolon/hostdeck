# 0031. Gravação em parcial, troca atômica e retomada

**Contexto.** Uma queda no meio do envio não pode destruir o original, e o envio precisa continuar depois.

**Decisão.**
- Grava em `.hostdeck-<hash>.part` no mesmo diretório. O hash cobre origem, destino, tamanho e data da
  origem: se ela mudar, o parcial antigo não é reconhecido.
- Os pedidos vão em paralelo, com janela de 8 MiB por tarefa e confirmação em ordem. A retomada recua uma
  janela, o máximo que pode ter ficado com buracos.
- Substitui com `posix-rename@openssh.com`. Sem a extensão, renomeia o original para `.bak`, põe o novo no
  lugar e só então apaga o antigo, restaurando-o se algo falhar.
- Destino que não existia usa rename sem substituição: um arquivo criado nesse meio-tempo vira conflito.
- Grava direto só quando criar o parcial dá *permissão negada*. Outros erros, como disco cheio, falham sem
  tocar no original.

**Consequência.** No caso de gravação direta, uma queda deixa o destino incompleto até a retomada. Um app encerrado
à força deixa parciais, que a política `Resume` aproveita.
