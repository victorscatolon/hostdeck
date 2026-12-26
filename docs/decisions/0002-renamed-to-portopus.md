# 0002: Hostdeck becomes Portopus, and some identifiers stay

**Context.** The app was published as Hostdeck up to 0.4.0. The old name is also part of what opens or finds the data of whoever
installed it.

**Decision.** Everything that is read by people, and the code, has the new name. These keep the old one, on purpose:

| What | Why |
|---|---|
| `hostdeck/...` labels in `crates/vault` and `crates/sync` | They are authenticated with the data: with others, no vault or sync opens |
| `app.hostdeck.desktop`, the app identifier | It names the data folder, and on macOS the app itself |
| `app.hostdeck.vault`, in the system keychain | It finds the saved key |
| `hostdeck.db` | The database file |
| `"hostdeck"`, the terminal theme that follows the app | It is saved in the preferences, which are synced |
| `Hostdeck`, the Google Drive folder when none is set | Another name would start an empty sync |
| `hostdeck:` in the ids derived by `crates/formats` | Other ids would duplicate the items of linked collections |

What the app writes to files has the new name, and reading accepts both: `hostdeck://` links, dashboards, `{{vault:hostdeck-...}}`
references, partial files, unsent external edits and `HOSTDECK_DATA_DIR`.

The release also accepts the `HOSTDECK_OAUTH_CLIENTS` secret of the repository.

On Windows the name also identifies the installation, so `src-tauri/windows/hooks.nsh` removes the old one. On Linux the packages
declare that they replace `hostdeck`.

**Consequences.** A search for the old name still finds these places, and they must not be "finished". Hostdeck 0.4.0 and earlier
do not understand the links and files written with the new name. Updates of the old version depend on GitHub redirecting the old
repository address: no other repository can take the name `hostdeck`.
