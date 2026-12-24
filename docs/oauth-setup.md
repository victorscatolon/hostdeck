# Registro dos client IDs (Google Drive, Dropbox, OneDrive)

Sem client ID o serviço não aparece como opção. O fluxo é o de app instalado: código com PKCE (S256),
navegador do sistema e retorno em `http://…/callback` na própria máquina.

> **Estado da validação:** o fluxo e as chamadas foram testados contra um servidor HTTP local que imita os
> três serviços (`crates/sync/tests/oauth.rs`). **Ainda não foram validados com contas reais.** Faça isso
> com cada serviço antes de publicar.

## Configuração

`hostdeck_sync::oauth::OAuthClients` aceita este JSON. A camada Tauri decide de onde ele vem.

```json
{
  "googleDrive": { "clientId": "…apps.googleusercontent.com", "clientSecret": "…" },
  "dropbox": { "clientId": "app key" },
  "oneDrive": { "clientId": "GUID do aplicativo" }
}
```

Opcionais: `redirectPort` (porta fixa) e `endpoints` (`authorize`, `token`, `api`, `content`), para testes ou
nuvens nacionais. Um client ID não é segredo e pode ir no binário.

## Google Drive

1. No [Google Cloud Console](https://console.cloud.google.com/), crie um projeto e ative a **Google Drive API**.
2. Configure a tela de consentimento e adicione só o escopo `https://www.googleapis.com/auth/drive.file`.
3. Crie uma credencial **ID do cliente OAuth**, tipo **App para computador**.
4. Copie o ID e o "client secret". O Google trata apps instalados como clientes públicos, então esse valor
   não é confidencial; informe-o se a credencial tiver um.
5. Publique o app. Em modo de teste só entram os usuários de teste cadastrados.

O retorno usa `http://127.0.0.1` com porta livre e não precisa ser cadastrado. Com `drive.file` o app só vê
os arquivos que ele criou. O campo "pasta" é o nome de uma pasta no Meu Drive (padrão: `Hostdeck`).

## Dropbox

1. No [App Console](https://www.dropbox.com/developers/apps), crie um app com **Scoped access** e **App folder**.
2. Em **Permissions**, marque `files.metadata.read`, `files.content.read` e `files.content.write`.
3. Em **Settings → Redirect URIs**, cadastre exatamente `http://localhost:48653/callback`.
4. Copie a **App key**. O secret não é necessário com PKCE.

O Dropbox compara o endereço de retorno por inteiro, por isso a porta é fixa. Se ela estiver ocupada, a
autorização falha com uma mensagem que cita a porta. Para usar outra, mude o cadastro e `redirectPort`.

## OneDrive

1. No [Microsoft Entra](https://entra.microsoft.com/), abra **Registros de aplicativo → Novo registro**.
2. Em tipos de conta, escolha contas de qualquer organização **e contas pessoais da Microsoft**.
3. Em **Autenticação**, adicione a plataforma **Aplicativos móveis e de desktop** com o endereço
   `http://localhost/callback`. A porta é ignorada para `localhost`, mas o caminho precisa ser esse.
4. Permita fluxos de cliente público.
5. Em **Permissões de API → Microsoft Graph → Delegadas**, adicione `Files.ReadWrite.AppFolder` e
   `offline_access`.
6. Copie o **ID do aplicativo (cliente)**. Não crie segredo.

Os dados ficam na pasta do app no OneDrive.

## Tokens

O refresh token fica cifrado no banco local. A Microsoft pode trocá-lo a cada uso, e o novo é salvo na hora.
Se o usuário revogar o acesso, o sync falha com `AuthFailed` e detalhe `oauthExpired`: ofereça autorizar de
novo.

## Roteiro de validação com contas reais

Para cada serviço: autorizar; configurar; entrar em um segundo dispositivo; editar nos dois; esperar mais de
uma hora (renovação do token) e sincronizar; revogar o acesso na conta e conferir o pedido de nova
autorização.
