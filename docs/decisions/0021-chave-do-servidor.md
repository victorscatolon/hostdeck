# 0021: Chave do servidor divergente é sempre bloqueada

**Contexto.** Um servidor costuma ter várias chaves. Aceitar em silêncio uma de outro algoritmo permitiria trocar a
identidade de um host já conhecido.

**Decisão.** O delegate só é consultado quando não há nenhuma chave salva para o endereço. Os algoritmos das chaves
salvas são negociados primeiro, para o servidor apresentar a que sabemos verificar. Qualquer outra gera
`HostKeyChanged`, com as duas fingerprints em `detail`. Uma chave salva ilegível falha em vez de valer como ausente.
A regra vale para cada salto.

**Consequência.** Quem troca a chave do servidor de propósito precisa esquecer a antiga no app.
