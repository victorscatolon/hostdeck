# 0126: System notifications

**Context.** Git and boards tell about reviews, pipelines, mentions and cards while the user is in another program, and clicking
has to open the item. The stable `tauri-plugin-notification` does not promise the click on the desktop.

**Decision.** `src-tauri/src/notify.rs` uses `notify-rust`, which tells the click apart on the three systems. The UI decides what
to announce, through `src/lib/notifications.ts`, because the texts and the preferences are there; the core only shows it, brings
the window back and returns `target` in `notification:opened`. It refuses with the vault locked.

The text of a pull request or a card may show up on a locked screen, so by default a notification only has the project or the key
and what happened. A preference adds the title. With Portopus in front, the notice appears inside the app instead.

**Consequences.** Each notification holds a thread until the system says it is gone. On Windows the click only counts while the
banner is on the screen: from the notification centre it does nothing, since that would need a COM server registered by the
installer. Builds that were not installed appear under the name of PowerShell.
