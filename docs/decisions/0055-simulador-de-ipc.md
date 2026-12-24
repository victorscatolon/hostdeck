# 0055: Simulador de IPC só para desenvolvimento

**Contexto.** A interface precisa ser vista e testada sem o núcleo nem servidores.

**Decisão.** `dev/` tem entrada e configuração do Vite próprias. Ela instala um núcleo falso em
`__TAURI_INTERNALS__` e carrega o mesmo `src/main.ts`. O código do app não sabe que ele existe.

| Comando | Uso |
|---|---|
| `pnpm dev:mock` | Interface em 127.0.0.1:1421. Parâmetros: `theme`, `locale`, `state`, `empty`, `transfers`, `nogpu` |
| `pnpm smoke` | Fluxos completos em navegador real |
| `pnpm shots` | Refaz `docs/screenshots/` |
| `pnpm measure` | Mede grade e repouso (sirva antes o build com `dev/serve-csp.mjs`) |

**Consequência.** `pnpm check:bundle` procura marcas do simulador em `dist/`. O simulador não prova a integração com
o núcleo: ele segue os tipos do contrato, não o comportamento real.
