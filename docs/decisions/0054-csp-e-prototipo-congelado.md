# 0054: CSP restrita e protótipo congelado

**Contexto.** A janela roda com `default-src 'self'`, sem `unsafe-eval`, e com `freezePrototype`.

**Decisões**
- `style-src 'unsafe-inline'` é necessário: xterm, CodeMirror e Reka UI criam `<style>` em execução. O Tauri acrescenta
  nonces à CSP, e um nonce anula o `'unsafe-inline'`: use `dangerousDisableAssetCspModification: ["style-src"]`.
- O vue-i18n 11 interpreta as mensagens, sem `new Function`.
- Com o protótipo congelado, `x.toString = f` lança erro, e o xterm não abria. Um plugin do Vite
  (`vite.shared.ts`) cria antes a propriedade própria nas dependências que fazem isso.

**Consequência.** `pnpm check:bundle` reprova `eval`, recurso remoto e atribuições que quebrariam. Os fluxos e
screenshots rodam sob a mesma CSP e com o protótipo congelado.
