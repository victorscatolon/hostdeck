# 0053: Dragging with pointer events

**Context.** With Tauri's `onDragDropEvent` active, WebView2 turns off HTML5 drag and drop.

**Decision.** Internal dragging uses pointer events. Dragging from the system uses Tauri's event, and both reach the same
destination (`src/lib/file-drag.ts`). The physical position is divided by `devicePixelRatio`.

**Consequence.** Dragging from the app to Explorer or Finder is not possible. The same action exists on the keyboard (F5).
