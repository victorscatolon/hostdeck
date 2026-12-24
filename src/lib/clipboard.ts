import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";
/** Pelo plugin, e não `navigator.clipboard`, que pede permissão na WebView a cada leitura. */
export const copyText = (text: string) => writeText(text);
export const pasteText = () => readText();
