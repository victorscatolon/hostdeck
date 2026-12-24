import { writeText } from "@tauri-apps/plugin-clipboard-manager";
/** Through the plugin rather than `navigator.clipboard`, which depends on the focus. Reading is up to the core, in `terminalClipboard`. */
export const copyText = (text: string) => writeText(text);
