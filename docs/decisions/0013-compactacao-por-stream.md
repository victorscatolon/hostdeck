# 0013: cada dispositivo compacta só o próprio log

**Contexto.** Um snapshot global exigiria coordenação e saber até onde cada dispositivo leu.

**Decisão.** O snapshot resume apenas o que o dono publicou e é montado a partir do storage, não do banco local. O
log só é apagado depois do snapshot completo. Remover um dispositivo republica o conteúdo dele antes de apagar.

**Consequência.** Sem locks e sem prazo para quem está offline. Segredos locais não enviados não vazam para o
snapshot. O volume cresce com dispositivos × registros, aceitável para este tipo de dado.
