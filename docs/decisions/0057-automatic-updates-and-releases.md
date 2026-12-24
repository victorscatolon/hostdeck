# 0057: Automatic updates and releases

**Context.** An SSH client that stays on an old version keeps its security flaws, and [0056](0056-window-closing-and-updates.md)
only looked for updates when asked. Publishing was manual, from a tag.

**Decision**
- The app looks for a new version when it opens and once a day, after the vault is unlocked. One preference, on by default,
  turns it off. The request goes to GitHub and carries nothing about the person or their data.
- It only tells that there is a version. Downloading and installing each need a click, because restarting interrupts sessions
  and transfers.
- The core closes before the installer runs on Windows: the updater ends the process there without the normal exit, which
  would leave a copied secret in the clipboard and the database open.
- Merging a new version into `main` publishes it, if CI passes and the three systems build. One final job checks the
  signatures against the public key, writes `latest.json` and publishes. `tauri-action` was dropped: its parallel jobs rewrite
  the same `latest.json`, and its addresses use GitHub's API, which limits requests per IP.

**Consequences.** The app now uses the network without a request, once a day. A bad version reaches people without a last
manual check: the fix is a new version, because the updater never goes back to an older one.
