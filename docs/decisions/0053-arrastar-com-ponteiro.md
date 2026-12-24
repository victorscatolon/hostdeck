# 0053: Arrastar por eventos de ponteiro

**Contexto.** Com o `onDragDropEvent` do Tauri ativo, a WebView2 desliga o arrastar e soltar do HTML5.

**Decisão.** O arraste interno usa eventos de ponteiro. O arraste vindo do sistema usa o evento do Tauri, e os dois
chegam ao mesmo destino (`src/lib/file-drag.ts`). A posição física é dividida por `devicePixelRatio`.

**Consequência.** Não dá para arrastar do app para o Explorer ou o Finder. A mesma ação existe por teclado (F5).
