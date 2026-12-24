# Guia de desenvolvimento em paralelo

Leia `PLAN.md` (requisitos), `crates/core/src/*` (contratos) e `src/ipc/commands.ts` (IPC).

- Cada agente altera **só o próprio diretório**. `crates/core`, `Cargo.toml` da raiz, `src/ipc/commands.ts`
  e `docker/` são do tech lead: peça mudanças a ele no relatório, ou contorne dentro do seu crate.
- Dependências novas vão no `Cargo.toml` do seu crate, na versão estável atual, com features mínimas.
  TLS sempre `rustls` com `ring` (sem OpenSSL nem aws-lc). SQLite sempre via `sqlx` do workspace.
- Sua compilação usa um diretório próprio: `CARGO_TARGET_DIR=E:/hostdeck-target/<crate>` e
  `CARGO_BUILD_JOBS=4`. Use sempre `-p hostdeck-<crate>`.
- Sem `unwrap`/`expect`/`panic` fora de testes, sem `TODO`, sem mock em código de produção, sem segredos
  em log, erro ou `Debug`. `cargo clippy --all-targets -- -D warnings` e `cargo fmt` limpos.
- Comentários em português, só para o que o código não mostra.
- Não faça commit. Não toque em contêineres, portas ou arquivos de outros projetos: há outro sistema em uso
  no Docker do WSL. Nunca use `docker prune`, `docker stop` global ou `wsl --shutdown`.
- Comandos lentos: divida em partes independentes e rode em paralelo, sem deixar de rodar nenhum teste.
- Decisões relevantes: `docs/decisions/NNNN-titulo.md`, curtas (contexto, decisão, consequência).

## Serviços de teste (já no ar, `docker/compose.yml`, em 127.0.0.1)

| Serviço | Porta | Acesso |
|---|---|---|
| OpenSSH | 42022 | `deck` / `deck-test`, ou a chave `docker/sshd/id_test`; host interno `ssh-inner:22` via jump |
| vsftpd | 42121 (FTP e FTPS), 42990 (FTPS implícito) | `deck` / `deck-test`; só `LIST`; dados em 42130–42169 |
| ProFTPD | 42221 (FTP e FTPS) | `deck` / `deck-test`; `MLSD` e `MFMT`; dados em 42170–42189 |
| MySQL 8.4 | 43306 | `deck` / `deck-test` (root: `hostdeck-test`), banco `hostdeck`; `mysql:3306` por dentro do SSH |
| PostgreSQL 17 | 45432 | `deck` / `deck-test`, banco `hostdeck`; `postgres:5432` por dentro do SSH |
| MinIO | 49000 | `hostdeck` / `hostdeck-test` |
| WebDAV | 48080 | `deck` / `deck-test` |

Testes de integração ficam em `crates/<crate>/tests/` marcados com `#[ignore = "requer docker/compose.yml"]`
e rodam com `cargo test -p hostdeck-<crate> -- --ignored`. Cada teste cria e remove os próprios dados com nome único.
