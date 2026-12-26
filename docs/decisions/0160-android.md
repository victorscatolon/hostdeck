# 0160: Android app

**Context.** People asked for their hosts on a phone. The core already compiled without what only exists on a desktop, but no
mobile build was ever tried, and the interface was made for a window with a mouse.

**Decision.** The same app, built by Tauri as an APK for `arm64-v8a`, published with the release and not in a store. The identifier
is `dev.portopus.app`, not the old one of the desktop: there is no vault to keep there, and it cannot change later.

- **What stays out:** local terminal, serial, X11, the MCP server, external editors and the containers of the device. The commands exist
  and answer that they are unavailable, and the interface does not offer them.
- **One plugin of our own**, in Kotlin (`src-tauri/gen/android`), does what the system asks for: choosing and saving files,
  fingerprint, notifications, the service that keeps connections and the behaviour of the keyboard.
- **Files.** Android gives documents, not paths. What is opened is copied into the app. What is saved is written inside the app
  and taken to the chosen place when the command ends, by the wrapper of `invoke` in `src/ipc/invoke.ts`, so the core
  did not change.
- **Vault key.** It is encrypted by a key of the Android Keystore that needs a fingerprint or a face at every use. Enrolling
  another one discards it, and the master password is asked again.
- **Connections with the app away.** A foreground service, with a notification, exists only while something is open. Its type is
  `specialUse`: the others have a time limit or do not describe an SSH session.
- **Scripts of the API client** keep a process of their own ([0090](0090-scripts-in-a-separate-process.md)). Android only runs programs
  from the folder of the libraries, so the script host is packaged as one and the libraries are extracted at installation.
- **Certificates** are checked by the system, through the Kotlin half of `rustls-platform-verifier`.
- **Interface.** Below 720 px there is one pane at a time and the sidebar is a drawer. On touch screens a tap opens, holding
  opens the menu, nothing is dragged, and terminals and remote screens have a bar with the keys the keyboard lacks.
- **Terminal without WebGL.** In the emulator it drew half of each letter without any error, so there was no way to fall back.
- **Updates.** The app only tells about a new version and opens its page: installing an APK from inside the app would need a
  permission to install programs.

**Consequences.** The APK is signed by a key that can never be lost or changed: Android refuses an update signed by another one,
and only uninstalling, which deletes the vault, gets around it. The files of `gen/android` are ours to keep up when Tauri changes
its template. Google plans to ask developers of apps outside stores to identify themselves, which may need a registration
later. 32-bit phones are left out.
