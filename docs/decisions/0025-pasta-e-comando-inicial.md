# 0025: Pasta e comando iniciais do terminal remoto

**Contexto.** O SSH não tem como pedir um shell em uma pasta.

**Decisão.** Com `cwd`, abrimos `exec /bin/sh -c 'cd <pasta>; exec "$SHELL" -l'`, com o caminho entre aspas simples e `./`
antes de caminhos relativos. O comando inicial é digitado no shell já aberto, para ter aliases e aparecer no histórico.

**Consequências.** `cwd` exige `/bin/sh` no servidor. Se a pasta não existir, o erro aparece e o shell abre na pasta inicial.
O comando inicial roda de novo a cada reconexão.
