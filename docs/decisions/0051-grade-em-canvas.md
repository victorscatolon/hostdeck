# 0051: Grade em canvas própria

**Contexto.** Resultados com 100 mil linhas precisam rolar a 60 fps, com valores exatos.

**Decisão.** Um canvas do tamanho da área visível desenha só as células à vista, sob demanda, sem laço de animação.
Acima de 12 milhões de pixels de altura a rolagem é escalada, pois os navegadores limitam a altura de um elemento.
Um espelho `role=grid` com a janela visível atende leitores de tela.

Valores são sempre texto. A ordenação compara sinal, magnitude e dígitos (`src/lib/decimal.ts`), sem `Number`.
Ordem e filtro valem para as linhas já carregadas; a tela avisa quando há mais no servidor.

**Consequência.** Medido com `pnpm measure`: de 1 a 3 ms de thread principal por quadro com 100 mil linhas.
Seleção, cópia e edição são código nosso, coberto por testes.
