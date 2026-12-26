# Release and signing

Merging a new version into `main` publishes it: `release.yml` runs CI, builds the installers of the three systems and the APK, checks them
and creates the tag and the GitHub release. Installed copies find it within a day.

An ordinary build (`pnpm tauri build`) does not look for updates. Publishing requires the update key below, only once.

## 1. Update key

```
pnpm tauri signer generate -w <safe folder>/portopus-updater.key
```

- The **public** key goes in `plugins.updater.pubkey` of `src-tauri/tauri.release.conf.json`.
- The **private** one and its password become the GitHub secrets `TAURI_SIGNING_PRIVATE_KEY` and
  `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
- Keep a copy outside the repository. Without it, whoever already installed the app receives no more updates.

The release refuses to run without the public key, and to publish if the signatures do not match it.

## 2. Update address

The app reads `latest.json` from the latest release, at the address in `endpoints`, in the same file. `dev/release.ts` writes
it. GitHub does not count drafts and pre-releases as the latest release. The address only works while the repository is public.

## 3. System signing

| System | What is needed | Without it |
|---|---|---|
| Windows | Signing certificate (OV/EV) or Azure Trusted Signing in `bundle.windows`. The workflow has no step for it yet | SmartScreen warns on install |
| macOS | Apple Developer account: "Developer ID Application" certificate and notarization | Gatekeeper blocks the first opening, and the keychain may ask again after an update |
| Linux | Nothing is mandatory | — |

macOS builds have an ad-hoc signature (`signingIdentity: "-"`), without which Apple Silicon does not run the app. With a
certificate, remove that line from `tauri.release.conf.json` and pass the
[`APPLE_*` variables](https://tauri.app/distribute/sign/macos/) to the build step of `release.yml`.

## 4. Android key

Android only accepts an update signed by the same key as the installed app. Create it once:

```
keytool -genkeypair -storetype PKCS12 -keystore portopus-android.p12 -alias portopus -keyalg RSA -keysize 4096 -validity 36500 -dname "CN=Portopus"
```

- The secrets `ANDROID_KEYSTORE`, with the file in base64 (`base64 -w0 portopus-android.p12`), and
  `ANDROID_KEYSTORE_PASSWORD` go to GitHub. Without them the release stops before publishing anything.
- **Keep a copy with the update key.** If it is lost, nobody receives another update without uninstalling, which deletes the
  vault of that device.

To sign on your own computer, create `src-tauri/gen/android/keystore.properties`, which git ignores, with `storeFile`, `keyAlias` and
`password`.

The updater does not work on Android: the app reads the latest release on GitHub, tells about it and opens its page.

## 5. OAuth client IDs (optional)

Google Drive, Dropbox and OneDrive only work in builds with client IDs. `release.yml` embeds the ones in the
`PORTOPUS_OAUTH_CLIENTS` repository secret, which has the same content as `oauth.json`
([oauth-setup.md](oauth-setup.md)):

```sh
gh secret set PORTOPUS_OAUTH_CLIENTS < oauth.json
```

The secret only keeps the values out of the repository and the logs: anyone can extract them from the published app. A service
that is missing from the secret does not work in the release, and without the secret none of the three does.

## 6. Third-party notices

`pnpm tauri build` runs `pnpm notices`, which collects the licence texts of the crates, npm packages and fonts in the
installers. The app shows them under Preferences → About. The build fails if a dependency has no text: get it from the
project's repository, save it in `dev/notices/` and add it to `UPSTREAM` in `dev/notices.mjs`.

The AppImage also carries system libraries, such as WebKitGTK, which are LGPL. The notices mention them, but the contents of
a real AppImage were not checked yet: do it with the first draft release, looking for the licence files in `usr/share/doc`.

## Publishing

Releases follow the branches in [CONTRIBUTING.md](../CONTRIBUTING.md#branches):

1. Create `release/x.y.z` from `develop`.
2. On it, set the version in `package.json` (the installers use this one) and in `Cargo.toml`, run
   `cargo update --workspace` to update `Cargo.lock`, and update [CHANGELOG.md](../CHANGELOG.md). Only fixes for this
   version go in from here on.
3. Before merging, run what CI does not: the APK on a phone, installed over the previous version, the [end-to-end test](development.md#end-to-end) on Windows and, if the app or its
   dependencies changed enough to matter, the measurements in [performance.md](performance.md).
4. Merge the branch into `main`, and follow the "Release" workflow. If a job fails for an outside reason, run the failed jobs
   again: nothing is published until all of them pass.
5. Merge the release branch back into `develop`, so that it gets the version and the fixes.

An urgent fix does the same from `main`, on `hotfix/x.y.z`. `node dev/release.ts check` tells, before the merge, if something is
missing.

A push to `main` whose version already has a tag only runs CI. To withdraw a bad version, publish a fix with a higher number:
the app never goes back to an older one.
