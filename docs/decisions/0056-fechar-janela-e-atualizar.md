# 0056: Janela e atualização

**Contexto.** A janela nasce oculta, e fechar o app pode descartar edições.

**Decisões**
- O frontend mostra a janela depois de montar, já com o tema aplicado, mesmo que a montagem falhe.
- Fechar a janela consulta as mesmas travas de fechar abas. Isso exige `core:window:allow-destroy`: sem ela, a
  janela não fecha.
- A busca de atualização só ocorre quando a pessoa pede, em Preferências. O app não usa a rede sem um pedido.
- Tema e idioma ficam também no `localStorage`: a tela de desbloqueio precisa deles antes de abrir o cofre.

**Consequência.** Com o cofre bloqueado, a janela fecha sem perguntar.
