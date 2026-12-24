# 0023: Backpressure do terminal por bytes confirmados

**Contexto.** A WebView desenha mais devagar do que a rede entrega.

**Decisão.** O núcleo conta os bytes entregues e não confirmados. Acima de 512 KB para de ler o canal, a janela SSH não
é devolvida e o processo remoto bloqueia. A saída sai em lotes de até 64 KB com intervalo mínimo de 4 ms, e o primeiro
byte após uma pausa sai na hora. A entrada corre à parte, então o Ctrl+C passa com a saída parada.

**Consequências.** Quem não chama `ack` congela o terminal. Além do limite, cada terminal pode reter
até duas janelas do canal (4 MB): uma já lida e outra em trânsito.
