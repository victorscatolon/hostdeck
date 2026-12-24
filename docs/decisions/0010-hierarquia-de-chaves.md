# 0010: hierarquia de chaves do cofre

**Contexto.** Trocar a senha não pode exigir recifrar tudo, e o sync precisa publicar algo que a senha mestra
abra em outro dispositivo sem pedir a senha de novo ao configurar.

**Decisão.** A senha deriva (Argon2id, 64 MiB, 3 passadas, 4 lanes) uma chave que só cifra outras duas: a chave
de dados e uma chave auxiliar aleatória. A de dados também é cifrada pelo kit de recuperação e, se ligado, por
uma chave guardada no chaveiro do sistema. A auxiliar é a que vai, cifrada, para o storage de sync. Cada troca de
senha gera uma auxiliar nova.

**Consequência.** O cabeçalho pode ficar em claro no banco. A chave de dados nunca sai do dispositivo. Usar o kit
troca a senha e o próprio kit. Quem copiou um cabeçalho antigo e sabe a senha antiga ainda abre a chave de dados,
que não muda com a senha.
