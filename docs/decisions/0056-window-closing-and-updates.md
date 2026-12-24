# 0056: Window and updates

**Context.** The window is born hidden, and closing the app may discard edits.

**Decisions**
- The frontend shows the window after mounting, with the theme already applied, even if mounting fails.
- Closing the window consults the same guards as closing tabs. That requires `core:window:allow-destroy`: without it, the
  window does not close.
- The update check only happens when the person asks for it, in Preferences. The app does not use the network without a request.
  Changed by [0057](0057-automatic-updates-and-releases.md).
- Theme and language are also kept in `localStorage`: the unlock screen needs them before the vault opens.

**Consequence.** With the vault locked, the window closes without asking.
