# 0054: Strict CSP and frozen prototype

**Context.** The window runs with `default-src 'self'`, without `unsafe-eval`, and with `freezePrototype`.

**Decisions**
- `style-src 'unsafe-inline'` is needed: xterm, CodeMirror and Reka UI create `<style>` at runtime. Tauri adds nonces to the
  CSP, and a nonce cancels `'unsafe-inline'`: use `dangerousDisableAssetCspModification: ["style-src"]`.
- vue-i18n 11 interprets the messages, without `new Function`.
- With the prototype frozen, `x.toString = f` throws, and xterm would not open. A Vite plugin (`vite.shared.ts`) creates the
  own property first in the dependencies that do that.

**Consequence.** `pnpm check:bundle` fails on `eval`, remote resources and assignments that would break. The flows and
screenshots run under the same CSP and with the prototype frozen.
