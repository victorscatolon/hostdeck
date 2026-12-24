# Publicação e assinatura

Um build comum (`pnpm tauri build`) não procura atualizações: a tela de preferências avisa que não há servidor configurado.
Para publicar com atualização automática é preciso preparar três coisas, uma única vez.

## 1. Chave de atualização

```
pnpm tauri signer generate -w <pasta segura>/hostdeck-updater.key
```

- A chave **pública** vai em `plugins.updater.pubkey` de `src-tauri/tauri.release.conf.json`.
- A **privada** e a senha viram os segredos `TAURI_SIGNING_PRIVATE_KEY` e `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` do GitHub.
- Guarde uma cópia fora do repositório. Sem ela, quem já instalou não recebe mais atualizações.

## 2. Endereço das atualizações

Preencha `endpoints` com um endereço público que sirva o `latest.json` gerado pelo `tauri-action`. Os arquivos de um release
do GitHub só servem para isso se o repositório for público; com ele privado, use outro (R2, S3, um site).

## 3. Assinatura do sistema

| Sistema | O que é preciso | Sem isso |
|---|---|---|
| Windows | Certificado de assinatura (OV/EV) ou Azure Trusted Signing em `bundle.windows` | SmartScreen alerta ao instalar |
| macOS | Conta Apple Developer: certificado "Developer ID Application" e notarização, nos segredos `APPLE_*` | O Gatekeeper bloqueia o app |
| Linux | Nada é obrigatório | — |

## Publicar

1. Ajuste a versão em `package.json` e em `Cargo.toml`.
2. Crie a tag `vX.Y.Z` e envie. O workflow `release.yml` gera os instaladores dos três sistemas em um rascunho.
3. Teste os instaladores do rascunho e publique.

O workflow recusa publicar enquanto `tauri.release.conf.json` tiver os valores `PREENCHER_`.
