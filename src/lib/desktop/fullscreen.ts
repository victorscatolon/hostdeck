import { getCurrentWindow } from "@tauri-apps/api/window";
import { isAndroid } from "@/lib/platform";
/** The window, not the page: in the full screen of the page, Esc leaves it instead of reaching the remote computer. */
export const setFullscreen = async (on: boolean) => {
  if (!isAndroid) await getCurrentWindow().setFullscreen(on);
};
