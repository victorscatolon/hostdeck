# 0050: Painéis em lista plana

**Contexto.** Desenhar a árvore de splits com componentes recursivos remonta os painéis quando a árvore muda, e um
terminal remontado perde a sessão.

**Decisão.** A árvore (`src/lib/layout.ts`) só descreve geometria. Os painéis são uma lista plana, com posição
absoluta e chave pelo id. Abas ocultas continuam montadas com `v-show` e só montam na primeira visita. Bloquear
o cofre esconde a casca e a torna inerte, sem derrubar sessões.

**Consequência.** Dividir, fechar e redimensionar nunca reiniciam um painel vivo. Uma aba aberta ocupa memória até ser
fechada.
