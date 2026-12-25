import { getCurrentWindow } from "@tauri-apps/api/window";
/** The window, not the page: in the full screen of the page, Esc leaves it instead of reaching the remote computer. */
export const setFullscreen = (on: boolean) => getCurrentWindow().setFullscreen(on);
