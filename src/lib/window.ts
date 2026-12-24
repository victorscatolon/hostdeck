import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";

/** The window is born hidden (`visible: false`): it only appears with the theme applied, without a white flash. */
export async function revealWindow() {
  const window = getCurrentWindow();
  await window.show();
  await window.setFocus();
}
/** Native title bar in the same theme. `system` goes back to following the system. */
export const setNativeTheme = async (theme: string) => getCurrentWindow().setTheme(theme === "light" || theme === "dark" ? theme : null);

/** Closing the window goes through the same guards as closing tabs (unsaved file, pending edit). */
export const guardClose = (mayClose: () => Promise<boolean>) =>
  getCurrentWindow().onCloseRequested(async (e) => {
    if (!(await mayClose())) e.preventDefault();
  });
/** Taskbar or dock signal, until the window gets the focus. */
export const askAttention = () => getCurrentWindow().requestUserAttention(UserAttentionType.Informational);
/** Closes without asking anyone. */
export const closeWindow = () => getCurrentWindow().destroy();
