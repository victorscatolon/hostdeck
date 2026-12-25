# 0093: An isolated window for HTML

**Context.** The HTML of a response and the pages of `pm.visualizer` are hostile, and the second needs its own scripts. A frame
in the main window would need a weaker CSP. Commands of the app have no permission per window in Tauri: any window could call
them.

**Decision.** They open in a window with its own scheme, whose content security policy forbids everything but inline styles and
`data:` images, inside a `sandbox` without an origin. Only the visualizer runs scripts. Navigation, new windows and downloads
are refused. The handler of the commands refuses any window that is not `main`, and no capability covers the others; tests
check both. Locking the vault closes these windows.

**Consequences.** Remote images, styles and libraries do not load, so a visualizer that takes a chart library from a CDN shows
nothing. Any window created in the future starts without commands.
