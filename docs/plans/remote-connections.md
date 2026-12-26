# Plano: novas conexões remotas

Decidido em 2026-12-25. Nada foi implementado até esta data. Versão prevista: 0.3.0, depois da 0.2.0.

## Escopo

Tudo sai em uma única versão, para o público do projeto, em Windows, Linux e macOS.

| Entra | Resumo |
|---|---|
| X11 | Encaminhamento no estilo `ssh -X`: cada programa abre em janela própria, fora do Portopus |
| Shell em contêiner | Docker e Podman, pelo SSH do host |
| VNC e RDP | Tela remota em um painel do app, direto ou por túnel SSH |
| Telnet e serial | No terminal que já existe |

Ficam de fora: Kubernetes, atalhos para programas externos (AnyDesk, TeamViewer, RustDesk, Parsec), Mosh, SPICE, NX/X2Go,
WinRM e XDMCP.

## Etapas

Cada branch sai de `develop` e volta para lá quando fica pronta, com ADR, testes, textos em inglês e português e resposta no
simulador (`dev/mock/ipc.ts`). Só a versão final é publicada.

| # | Branch | Pronto quando |
|---|---|---|
| 1 | Protótipo, sem publicar | 1080p a 30 fps no canvas, sem fila crescente nem travar o terminal; medido nos três sistemas |
| 2 | `feature/x11-forwarding` | `xeyes` abre em janela própria e um cookie errado é recusado |
| 3 | `feature/container-shell` | Abre `bash` ou, se faltar, `sh` em um contêiner do host |
| 4 | `feature/remote-desktop-vnc` | Funciona direto e por túnel, com TigerVNC no Docker e com Linux e Mac reais |
| 5 | `feature/remote-desktop-rdp` | Funciona com xrdp no Docker e com um Windows real |
| 6 | `feature/telnet-serial` | Funciona com um servidor Telnet e uma porta serial |
| 7 | `release/0.3.0` | Testes completos nos três sistemas |

O protótipo vem primeiro porque decide se a base de VNC e RDP se sustenta. Se falhar, o plano B é enviar os quadros
comprimidos à interface.

## Arquitetura

### X11

- Opção por host, desligada por padrão, com aviso: um servidor malicioso pode ler teclas e a tela de outros programas X.
- O `russh` 0.67.1 já tem `request_x11` e `server_channel_open_x11`; falta tratar os canais no `ClientHandler`.
- O servidor remoto recebe um cookie falso, conferido e trocado pelo real a cada conexão.
- Usa o servidor X instalado: o do sistema no Linux, XQuartz no macOS, VcXsrv ou similar no Windows. Se faltar, o app explica
  o que instalar.

### Shell em contêiner

- Nova origem `container` em `TerminalSource`: `docker exec -it` com PTY, pela conexão SSH do host.
- Aproveita a detecção de Docker ou Podman de `crates/observe`.
- Nomes de contêiner são entrada hostil e passam por `shell_quote`.

### VNC e RDP

- Nova entidade `RemoteDesktop`, no modelo de `DbConnection`: protocolo, endereço, porta, usuário, senha e host SSH opcional.
  Não é um valor novo de `HostProtocol`, para não quebrar o sync com versões antigas.
- Novo crate `crates/desktop`, com uma interface comum aos dois protocolos. O túnel usa `SshChannels::open_tcp`, sem abrir
  porta local.
- A decodificação fica no Rust. A interface recebe os retângulos alterados e os desenha em um canvas. A senha não passa pela
  WebView e a CSP não muda.
- Controle de fluxo como no terminal (ADR 0023), juntando as áreas pendentes em vez de enfileirar quadros antigos.
- VNC: `vnc-rs` 0.6.1. Sem senha, senha VNC ou login da Apple; sem TLS.
- RDP: `ironrdp` 0.19, com TLS e NLA (NTLM). Compila junto com o `portopus-ssh`; ainda não foi testado com um servidor real.
- Certificado RDP aprovado por impressão digital, com bloqueio se mudar, como no FTPS. Por túnel, o registro inclui o host
  SSH, para não confundir dois `127.0.0.1`.

### Telnet e serial

- Nova entidade `TerminalConnection` e novas origens `telnet` e `serial` em `TerminalSource`.
- Serial: `serial2-tokio`. A conexão sincroniza, mas o nome da porta fica só no aparelho.

## Recursos do RDP

- **Garantidos:** tela, teclado, mouse, texto copiado, redimensionamento, tela cheia e Ctrl+Alt+Del.
- **Se forem fáceis:** som do computador remoto, imagens e arquivos pela área de transferência e importação de `.rdp`. São
  cortados se atrasarem a versão.
- **Fora:** impressoras, vários monitores, microfone, H.264, Kerberos e RD Gateway.

## Comportamento

- VNC e RDP aparecem no cartão do host e em uma seção própria da barra lateral.
- Bloquear o cofre esconde a tela remota, mas mantém a conexão.
- VNC e Telnet sem criptografia são permitidos fora de um túnel, com aviso.
- Hosts de produção recebem só a marca visual.

## Riscos

- **Desempenho da WebView**, principalmente em 4K e no Linux.
- **Teclado:** acentos, ABNT2, AltGr e atalhos do sistema. O RDP usa a posição da tecla e o VNC usa o símbolo, então cada um
  precisa do próprio mapeamento.
- **Compatibilidade:** servidores RDP que só ofereçam H.264 e servidores VNC que exijam TLS não vão funcionar.
- **Versão única:** o atraso de uma etapa atrasa todas.

## Em aberto

- Há um adaptador ou uma placa USB para testar a serial? Sem isso, o teste usa uma porta virtual e a serial sai como
  experimental.
- Os testes em máquinas reais (etapas 1, 4, 5 e 6) dependem do usuário.
