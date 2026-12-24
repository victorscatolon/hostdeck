# Hostdeck

Terminal SSH, arquivos por SFTP ou FTP e cliente de banco de dados em um só app desktop, organizado por **host**: cadastre o
servidor uma vez e abra terminal, arquivos e bancos a partir dele. Um banco acessível só pelo servidor abre por túnel SSH.

![Deck de hosts](docs/screenshots/deck-escuro.png)

- **Terminal:** abas e painéis, WebGL com fallback, túneis local, remoto e SOCKS5, snippets em vários hosts, jump hosts.
- **Arquivos:** dois painéis, fila com pausa e retomada, edição com aviso de mudança no servidor, comparação de pastas.
- **Bancos:** MySQL/MariaDB, PostgreSQL e SQLite, com edição em transação, exportação, importação, EXPLAIN e dump/restore.
- **Segurança:** dados cifrados com senha mestra (Argon2id, XChaCha20-Poly1305), chave de servidor trocada é bloqueada,
  confirmação digitada para comandos destrutivos em banco.
- **Importação:** `~/.ssh/config`, sessões do WinSCP e conexões do DBeaver, com senhas e túneis.
- **Sync opcional** e cifrado de ponta a ponta: pasta local, S3, WebDAV, SFTP, Google Drive, Dropbox e OneDrive.

As imagens usam dados de exemplo.

## Desenvolvimento

Requisitos: Rust estável, Node 24, pnpm 10 e os [pré-requisitos do Tauri](https://tauri.app/start/prerequisites/).

```
pnpm install
pnpm tauri dev       # app completo
pnpm dev:mock        # só a interface, com dados simulados
pnpm tauri build     # instalador do sistema atual
```

`HOSTDECK_DATA_DIR` troca a pasta de dados e `HOSTDECK_LOG` (ex.: `info`) liga o log em stderr.

### Testes

```
cargo test --workspace
pnpm typecheck && pnpm lint && pnpm test

docker compose -f docker/compose.yml up -d --build
cargo test --workspace -- --ignored
node dev/e2e.mjs <caminho do hostdeck.exe>       # app real, só no Windows
```

No Windows com Docker dentro do WSL, a porta do SSH pode travar com tráfego intenso: veja o
[ADR 0034](docs/decisions/0034-testes-e-encaminhamento-do-wsl.md).

## Arquitetura

| Pasta | Papel |
|---|---|
| `crates/core` | modelos, erros, relógio lógico e contratos; gera os tipos TypeScript |
| `crates/vault` | derivação de chave e criptografia |
| `crates/store` | SQLite local cifrado por registro e merge por campo |
| `crates/ssh` | conexões, terminal, túneis |
| `crates/transfer` | SFTP, FTP/FTPS e fila de transferências |
| `crates/db` | drivers, execução, introspecção, edição |
| `crates/sync` | provedores e protocolo |
| `crates/import` | importação do WinSCP e do DBeaver |
| `src-tauri` | comandos, eventos e ciclo de vida; camada fina |
| `src` | interface Vue; `src/ipc/commands.ts` é o contrato |
| `dev` | simulador de IPC e testes no navegador, fora do bundle |

O frontend só apresenta e envia intenções: conexões, segredos e regras ficam no Rust. Decisões em
[`docs/decisions`](docs/decisions), protocolo de sync em [`docs/sync-protocol.md`](docs/sync-protocol.md), design em
[`docs/design.md`](docs/design.md), OAuth em [`docs/oauth-setup.md`](docs/oauth-setup.md) e publicação em
[`docs/release.md`](docs/release.md). Medições em [`docs/performance.md`](docs/performance.md).
