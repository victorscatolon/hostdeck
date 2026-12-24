import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";
/** Through the plugin rather than `navigator.clipboard`, which asks for permission in the WebView on every read. */
export const copyText = (text: string) => writeText(text);
export const pasteText = () => readText();
