# Hostdeck: prompt de construção

Você é um engenheiro sênior de Rust, Tauri e frontend. Construa o **Hostdeck**, um app desktop que reúne em uma única ferramenta leve:

1. **Terminal SSH** (como o Termius)
2. **Gerenciador de arquivos SFTP** (como o WinSCP)
3. **Cliente de banco de dados** (como o DBeaver)

A ideia central é o **host**. O usuário cadastra o servidor uma vez e, a partir dele, abre terminal, arquivos e bancos sem repetir credenciais. Um banco acessível só pelo servidor abre por túnel SSH automático.

Use os apps citados apenas como referência de funcionalidade. Não copie código, ícones nem identidade visual.

## 1. Como trabalhar

- Trabalhe **uma fase por vez**, na ordem da seção 10. Ao fim de cada fase, rode os testes, mostre o que funciona e pare para minha aprovação.
- Antes de codar, apresente um plano curto com a estrutura de pastas e as dependências. Confira na documentação oficial a versão estável atual e a manutenção de cada uma.
- Se uma biblioteca sugerida aqui estiver abandonada ou não atender, proponha outra e explique o motivo.
- Nada de mock, botão sem função ou `TODO` escondido em uma fase entregue. O que ficar de fora deve ser dito claramente.
- Registre decisões importantes em `docs/decisions/`.

## 2. Stack

| Camada | Escolha |
|---|---|
| Shell do app | Tauri 2 |
| Núcleo | Rust + Tokio |
| Frontend | Vue 3 (`<script setup>`), TypeScript estrito, Vite, Pinia |
| Estilo | Tailwind CSS + componentes headless (Reka UI) |
| Terminal | xterm.js com addon WebGL |
| Editor SQL e de arquivos | CodeMirror 6 |
| SSH / SFTP | `russh` + `russh-sftp` |
| Bancos | `sqlx` (MySQL/MariaDB, PostgreSQL, SQLite) |
| Dados locais | SQLite |
| Storage para sync | Apache OpenDAL |
| Chaveiro do sistema | `keyring` |

Plataformas: Windows, macOS e Linux. Não use Electron nem bibliotecas pesadas de UI.

## 3. Arquitetura

Workspace Cargo com crates separados e testáveis sem a interface:

```
hostdeck/
  crates/
    core/      # modelos, erros, eventos
    vault/     # criptografia e segredos
    store/     # SQLite local e migrations
    ssh/       # conexões, PTY, túneis
    transfer/  # SFTP e fila de transferências
    db/        # drivers, introspecção, queries
    sync/      # provedores e resolução de conflitos
  src-tauri/   # comandos e permissões; camada fina
  src/         # frontend Vue
```

Regras:
- Toda conexão, criptografia e lógica de negócio fica no Rust. O frontend só apresenta e envia intenções.
- Segredos salvos nunca são devolvidos ao frontend, exceto quando o usuário pede explicitamente para revelar um deles.
- Dados de alto volume (saída do terminal, linhas de query, progresso) usam **Tauri Channels**, em lotes e de preferência binários, com backpressure. Não use eventos globais para isso.
- Terminal, SFTP e túneis de um mesmo host reutilizam a conexão SSH quando possível.
- Drivers de banco implementam uma trait comum, para permitir novos bancos depois.
- Toda operação longa pode ser cancelada.
- Gere os tipos TypeScript a partir do Rust (`specta` ou `ts-rs`).

## 4. Funcionalidades

### 4.1 Hosts
- Grupos aninhados, tags, cor, favoritos, busca e ambiente (dev, homologação, produção).
- Autenticação por senha, chave privada com passphrase, SSH agent e keyboard-interactive (2FA).
- Jump host / ProxyJump, keepalive e reconexão automática.
- Importação de `~/.ssh/config`.
- Identidades reutilizáveis entre hosts.
- Verificação da chave do servidor: confirmar na primeira conexão e **bloquear com alerta claro se ela mudar**.

### 4.2 Terminal
- Abas e painéis divididos, busca no histórico, links clicáveis, temas e fontes configuráveis.
- Snippets com variáveis, executáveis em um ou vários hosts após confirmação da lista de destinos.
- Port forwarding local, remoto e dinâmico (SOCKS5), com painel de túneis ativos.
- Terminal local.
- Aviso ao colar conteúdo com várias linhas.

### 4.3 Arquivos
- Dois painéis (local/remoto e remoto/remoto), com arrastar e soltar, inclusive a partir do sistema operacional.
- Fila de transferências com paralelismo configurável, pausa, retomada, nova tentativa, velocidade e tempo restante.
- Upload em arquivo temporário seguido de rename, quando o servidor permitir, para não deixar arquivo corrompido.
- Editar arquivo remoto no app ou em editor externo com envio ao salvar, avisando se ele mudou no servidor.
- Permissões, renomear, criar, excluir, busca e arquivos ocultos.
- Comparar e sincronizar pastas, sempre com prévia das mudanças.
- Botão "abrir terminal nesta pasta".

### 4.4 Bancos
- MySQL/MariaDB, PostgreSQL e SQLite no MVP. SQL Server, Redis, MongoDB e ClickHouse ficam para depois.
- Conexão direta ou por túnel SSH de um host cadastrado, com suporte a TLS.
- Árvore de schemas, tabelas, views, colunas, índices, chaves e procedures, com carregamento sob demanda.
- Editor SQL com várias abas, autocomplete baseado no schema, formatação, histórico e queries salvas.
- Executar seleção ou script, cancelar a query **no servidor** e ver tempo e linhas afetadas.
- Grade virtualizada com ordenação, filtro, cópia e edição de células. Edições ficam pendentes, com prévia do SQL antes de aplicar em transação.
- Edição só quando houver chave primária ou única. Sem ela, a grade fica somente leitura.
- Exportar CSV, JSON e SQL por streaming; importar CSV.
- Visualizar `EXPLAIN`.
- Preservar a precisão de `BIGINT` e `DECIMAL`: nunca convertê-los para `number` do JavaScript.

### 4.5 Integração entre os três
- Paleta de comandos (`Ctrl/Cmd+K`) para buscar hosts, bancos, snippets e ações.
- Workspaces que salvam e restauram abas e painéis.
- Clicar em um `.sql` remoto e executá-lo em um banco escolhido.
- Dump e restore de banco entre host e máquina local, com progresso.

### 4.6 Proteção de produção
- Conexões de produção têm indicação visual permanente.
- `UPDATE`/`DELETE` sem `WHERE`, `DROP` e `TRUNCATE` exigem confirmação digitada.
- Modo somente leitura por conexão, aplicado também na sessão do banco quando houver suporte.

## 5. Sincronização

O app é **local-first**: funciona por completo offline e sem conta. Sync é opcional, e o usuário escolhe onde guardar os dados.

### Provedores
- S3 e compatíveis (AWS, Cloudflare R2, Backblaze B2, MinIO), com endpoint customizado
- Google Drive, Dropbox e OneDrive (OAuth com PKCE no navegador do sistema)
- WebDAV / Nextcloud
- SFTP, inclusive em um host já cadastrado
- Pasta local, para iCloud Drive, Syncthing e similares
- Exportação e importação manual de arquivo criptografado

Uma trait `SyncProvider` abstrai todos. Para OAuth, deixe os client IDs em configuração e me diga como registrá-los.

### Protocolo
- **Criptografia ponta a ponta obrigatória.** O provedor nunca vê nomes de hosts, IPs ou credenciais.
- Não envie o arquivo SQLite. Sincronize registros criptografados.
- Cada dispositivo grava **somente no próprio prefixo**, em um log append-only de objetos imutáveis. Assim, não é preciso lock no storage.
- Ordene com relógio lógico híbrido (HLC). O merge é por campo, vence a última escrita, e exclusões usam tombstones.
- Guarde a versão perdedora em conflitos relevantes e permita restaurá-la.
- Crie snapshots periódicos e compacte sem quebrar dispositivos que ficaram muito tempo offline.
- Versione o formato. Um cliente antigo não pode corromper dados novos.
- Sincronize ao abrir, após mudanças (com debounce), em intervalo configurável e manualmente.
- Permita trocar de provedor migrando os dados e listar ou remover dispositivos. Explique na interface que remover um dispositivo não apaga o que ele já baixou, e ofereça rotação da chave.

### O que sincroniza
Hosts, grupos, identidades, conexões de banco, snippets, queries salvas, temas, atalhos e preferências. Senhas e chaves privadas têm uma opção separada, **desligada por padrão**. Histórico de terminal, resultados de queries e caches nunca sincronizam.

## 6. Segurança

- Senha mestra com Argon2id, que protege uma chave de dados aleatória. Trocar a senha recriptografa só essa chave.
- Dados cifrados com XChaCha20-Poly1305, nonce único por registro e identificador do registro como dado autenticado.
- Desbloqueio pelo chaveiro do sistema opcional e bloqueio por inatividade.
- Kit de recuperação gerado na criação. Avise que, sem senha e sem kit, os dados não podem ser recuperados.
- Limpe segredos da memória (`zeroize`) e nunca os grave em logs, erros ou relatórios.
- CSP restritiva, permissões mínimas do Tauri e nenhum conteúdo remoto na WebView.
- Limpeza opcional da área de transferência após copiar senha.
- Sem telemetria por padrão.
- Use bibliotecas criptográficas consolidadas. Não invente algoritmos.

## 7. Desempenho e GPU

A GPU serve para **desenhar a interface**. SSH, SFTP e queries dependem de rede, disco e CPU, e ficam no Rust assíncrono.

- Terminal renderizado por WebGL, com fallback automático se o contexto falhar ou for perdido.
- Grade de resultados em Canvas virtualizado, desenhando só as células visíveis. Mantenha seleção, teclado e acessibilidade.
- Animações apenas com `transform` e `opacity`. Evite blur em áreas grandes.
- Opção "Aceleração por GPU": automática ou desligada.
- Limite contextos WebGL: libere os de abas ocultas.
- Teste no WebView2, WKWebView e WebKitGTK. O Linux merece atenção especial ao WebGL.

Metas, medidas em build de release com o hardware informado:

| Métrica | Meta |
|---|---|
| Abertura até a interface utilizável | menos de 1 s |
| Memória ociosa, somando os processos da WebView | menos de 200 MB |
| Instalador (sem embutir a WebView) | menos de 20 MB |
| Rolagem da grade com 100 mil linhas | 60 fps |
| CPU ociosa | perto de 0% |

Pagine ou faça streaming dos resultados; nunca carregue uma tabela inteira na memória. Crie benchmarks e informe os números reais, mesmo quando a meta não for atingida.

## 8. Interface

Um painel de controle preciso e calmo, denso sem ser poluído, para quem passa o dia nele.

- **Layout:** barra lateral recolhível com os hosts, área central com abas e painéis divisíveis, e barra de status com conexão, latência, túneis, transferências e sync.
- **Conceito visual:** "deck" de hosts. Cada host é um cartão compacto com estado, ambiente e três ações diretas: terminal, arquivos e banco.
- **Cores:** temas claro e escuro, neutros levemente tingidos e uma única cor de destaque. Vermelho e âmbar ficam reservados para perigo e produção.
- **Tipografia:** uma sans legível para a interface e uma mono para terminal, SQL e dados. Fontes embutidas no app.
- **Evite:** gradientes roxos, glassmorphism, sombras pesadas, cards dentro de cards e emojis como ícones.
- Uso completo por teclado, atalhos configuráveis, foco visível, contraste WCAG AA e respeito a `prefers-reduced-motion`.
- Estados vazios, de carregamento e de erro desenhados. Erros dizem o que houve e o que fazer.
- Idiomas: português do Brasil e inglês, com i18n desde o início.

Antes das telas finais, apresente os tokens de design e a tela principal para eu aprovar.

## 9. Qualidade

- Testes unitários para vault, merge do sync e detecção de SQL perigoso.
- Testes de integração com Docker: OpenSSH, MySQL, PostgreSQL e MinIO.
- Teste de sync com três dispositivos simulados, edições concorrentes, relógios errados e quedas no meio do envio, verificando que todos convergem.
- `clippy` sem avisos, `cargo audit`, ESLint e checagem de tipos no CI.
- Sem `unwrap()` em caminhos de produção.
- Scripts de build para os três sistemas, atualização automática assinada e instruções de assinatura de código.
- README com instalação, desenvolvimento e arquitetura.

## 10. Fases

1. **Fundação:** workspace, tokens de design, tela principal, SQLite, vault e CI.
2. **SSH:** hosts, autenticação, known hosts, terminal com WebGL, abas e painéis.
3. **Arquivos:** SFTP, dois painéis, fila de transferências e edição remota.
4. **Bancos:** MySQL, PostgreSQL, SQLite, túnel, editor, grade e exportação.
5. **Sync:** protocolo, pasta local e S3 primeiro; depois WebDAV, SFTP e provedores OAuth.
6. **Integração:** paleta de comandos, workspaces, snippets, dump/restore e proteção de produção.
7. **Lançamento:** desempenho, acessibilidade, instaladores e atualização automática.
8. **Depois do lançamento:** Android e iOS com interface própria, começando por hosts, terminal e sync; novos bancos.

Mantenha os crates do núcleo compatíveis com mobile desde a fase 1.

Uma fase está pronta quando suas funções rodam de ponta a ponta contra serviços reais em Docker, os testes passam e não há erro conhecido omitido.

## Comece agora

Faça o desenvolvimento completo do projeto com agentes em paralelo para te ajudar, voce vai agir como techlead, testando, validando, juntanto o codigo e garantindo a qualidade. não parem até finalizar.