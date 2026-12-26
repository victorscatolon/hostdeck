# Plano: app para Android (.apk)

Combinado em 2026-12-26. Fica fora da 0.5.0. Identificador `dev.portopus.app`. Decisões em
[ADR 0160](../decisions/0160-android.md).

## Escopo

| Entra | Fica de fora |
|---|---|
| Cofre, sincronização, hosts, terminal SSH com barra de teclas, snippets, chaves e notas | Terminal local e serial |
| SFTP, bancos de dados, Git, quadros, dashboards e cliente de API com scripts | X11 |
| VNC e RDP com toque | Servidor MCP |
| Digital ou rosto, serviço em segundo plano e notificações | Editor externo e contêineres do aparelho |

## Etapas

1. **Compilar e abrir:** separar dependências de desktop, projeto Android e cofre abrindo no emulador.
2. **CI:** APK de teste arm64 em cada PR, como artefato.
3. **Núcleo:** certificados, SSH, sincronização, arquivos e reconexão.
4. **Interface:** tela estreita, teclado virtual, botão voltar, segurar para abrir menus e telas indisponíveis escondidas.
5. **Release:** APK assinado em `release.yml`, nome fixo para links, aviso de versão nova e documentação.

## Falta

- Testar em um celular de verdade, sobretudo economia de bateria, troca de rede e outros teclados.
- Testar Google Drive, Dropbox e OneDrive com contas reais: a volta do navegador para o app só foi escrita.
- Criar a chave de assinatura e os segredos do GitHub ([release.md](../release.md#4-android-key)). Sem eles, a release para.
- Atualizar de uma versão publicada para outra.

## Cuidados permanentes

- Perder a chave de assinatura significa que ninguém mais atualiza sem desinstalar, o que apaga o cofre. Guardar uma cópia
  junto da chave do atualizador.
- Verificação de desenvolvedores do Google: em outubro de 2026 valia no Brasil só para lojas participantes, não para APK baixado
  direto. A expansão mundial está prevista para 2027.
