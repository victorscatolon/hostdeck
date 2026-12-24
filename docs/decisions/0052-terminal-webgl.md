# 0052: Ciclo de vida do WebGL no terminal

**Contexto.** O navegador limita os contextos WebGL simultâneos, e o driver pode derrubá-los.

**Decisão.** Só terminais visíveis têm contexto. Ocultar a aba o libera; falha ou perda de contexto troca para o
renderizador DOM sem perder a tela. A preferência de GPU vale na hora. O `terminalAck` sai do callback de
`term.write`, em lotes de até 128 KB ou 40 ms: o núcleo só envia mais quando a tela acompanhou.

**Consequência.** Muitos terminais abertos não esgotam contextos. Voltar a uma aba recria o contexto.
