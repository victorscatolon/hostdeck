import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";
import { deviceBars, deviceHide } from "@/ipc/commands";
import { isAndroid } from "./platform";

/** The window is born hidden (`visible: false`): it only appears with the theme applied, without a white flash. */
export async function revealWindow() {
  if (isAndroid) return;
  const window = getCurrentWindow();
  await window.show();
  await window.setFocus();
}
/** Native title bar in the same theme. `system` goes back to following the system. */
export const setNativeTheme = async (theme: string) => {
  if (!isAndroid) await getCurrentWindow().setTheme(theme === "light" || theme === "dark" ? theme : null);
};
/** `#rrggbb`, whatever the format the theme uses. */
function asHex(color: string) {
  const context = document.createElement("canvas").getContext("2d");
  if (!context) return null;
  context.fillStyle = color;
  context.fillRect(0, 0, 1, 1);
  const [r, g, b] = context.getImageData(0, 0, 1, 1).data;
  return `#${[r, g, b].map((n) => n.toString(16).padStart(2, "0")).join("")}`;
}
/** Behind the clock and the buttons of the phone, the colour of the bar of the app. */
export async function paintBars(dark: boolean) {
  if (!isAndroid) return;
  const color = asHex(getComputedStyle(document.documentElement).getPropertyValue("--panel"));
  if (color) await deviceBars(color, dark);
}

/** Closing the window goes through the same guards as closing tabs (unsaved file, pending edit). */
export async function guardClose(mayClose: () => Promise<boolean>) {
  if (isAndroid) return;
  await getCurrentWindow().onCloseRequested(async (e) => {
    if (!(await mayClose())) e.preventDefault();
  });
}
/** Taskbar or dock signal, until the window gets the focus. */
export const askAttention = async () => {
  if (!isAndroid) await getCurrentWindow().requestUserAttention(UserAttentionType.Informational);
};
/** Closes without asking anyone. */
export const closeWindow = () => (isAndroid ? deviceHide() : getCurrentWindow().destroy());
