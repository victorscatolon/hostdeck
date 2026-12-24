# Registering the client IDs (Google Drive, Dropbox, OneDrive)

Without a client ID the service is not available. The flow is that of an installed app: code with PKCE (S256), system
browser and redirect to `http://…/callback` on the machine itself.

> **Validation status:** the flow and the calls were tested against a local HTTP server that imitates the three services
> (`crates/sync/tests/oauth.rs`). **They have not been validated with real accounts yet.** Do that with each service before
> publishing.

## Configuration

The app reads this JSON from `oauth.json` in its data folder, when it starts:

| System | Data folder |
|---|---|
| Windows | `%APPDATA%\app.hostdeck.desktop` |
| macOS | `~/Library/Application Support/app.hostdeck.desktop` |
| Linux | `~/.local/share/app.hostdeck.desktop` |

At build time, the same content in the `HOSTDECK_OAUTH_CLIENTS` environment variable is embedded in the app. If the file
exists, it replaces the embedded content entirely. The release workflow does not set the variable, so its builds have none of
the three services until someone adds it ([release.md](release.md#4-oauth-client-ids-optional)).

```json
{
  "googleDrive": { "clientId": "…apps.googleusercontent.com", "clientSecret": "…" },
  "dropbox": { "clientId": "app key" },
  "oneDrive": { "clientId": "application GUID" }
}
```

Optional: `redirectPort` (fixed port) and `endpoints`, for tests or national clouds, with all four addresses: `authorize`,
`token`, `api` and `content`. A client ID is not a secret and can go in the binary.

## Google Drive

1. In the [Google Cloud Console](https://console.cloud.google.com/), create a project and enable the **Google Drive API**.
2. Configure the consent screen as **External** and add only the scope `https://www.googleapis.com/auth/drive.file`.
3. Create an **OAuth client ID** of type **Desktop app**.
4. Copy the ID and the "client secret". Google treats installed apps as public clients, so this value is not confidential;
   provide it if the credential has one.
5. Publish the app, which requires the URLs of a home page and a privacy policy. In testing mode only the registered test
   users get in, and the authorization expires after 7 days.

The redirect uses `http://127.0.0.1` with a free port and does not need to be registered. With `drive.file` the app only sees
the files it created. The "folder" field is the name of a folder in My Drive (default: `Hostdeck`).

## Dropbox

1. In the [App Console](https://www.dropbox.com/developers/apps), create an app with **Scoped access** and **App folder**.
2. Under **Permissions**, tick `files.metadata.read`, `files.content.read` and `files.content.write`.
3. Under **Settings → Redirect URIs**, register exactly `http://localhost:48653/callback`.
4. Copy the **App key**. The secret is not needed with PKCE.

Dropbox compares the whole redirect address, which is why the port is fixed. If it is taken, the authorization fails with a
message that names the port. To use another one, change the registration and `redirectPort`.

## OneDrive

1. In [Microsoft Entra](https://entra.microsoft.com/), open **App registrations → New registration**.
2. Under account types, choose accounts in any organizational directory **and personal Microsoft accounts**.
3. Under **Authentication**, add the **Mobile and desktop applications** platform with the address
   `http://localhost/callback`. The port is ignored for `localhost`, but the path has to be this one.
4. Allow public client flows.
5. Under **API permissions → Microsoft Graph → Delegated**, add `Files.ReadWrite.AppFolder` and `offline_access`.
6. Copy the **Application (client) ID**. Do not create a secret.

The data is kept in the app's folder in OneDrive.

## Tokens

The refresh token is kept encrypted in the local database. Microsoft may replace it on every use, and the new one is saved
immediately. If the user revokes access, the sync fails with `AuthFailed` and detail `oauthExpired`. The interface does not
use that detail yet: it shows the general message for refused credentials, and the user has to authorize again in the sync
settings.

## Validation script with real accounts

For each service: authorize; set up; join from a second device; edit on both; wait more than an hour (token renewal) and
sync; revoke access in the account and check that a new authorization is requested.
