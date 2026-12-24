import { getCurrentWindow } from "@tauri-apps/api/window";

/** A janela nasce oculta (`visible: false`): só aparece com o tema aplicado, sem clarão branco. */
export async function revealWindow() {
  const window = getCurrentWindow();
  await window.show();
  await window.setFocus();
}
/** Barra de título nativa no mesmo tema. `system` volta a seguir o sistema. */
export const setNativeTheme = async (theme: string) => getCurrentWindow().setTheme(theme === "light" || theme === "dark" ? theme : null);

/** Fechar a janela passa pelas mesmas travas de fechar abas (arquivo não salvo, edição pendente). */
export const guardClose = (mayClose: () => Promise<boolean>) =>
  getCurrentWindow().onCloseRequested(async (e) => {
    if (!(await mayClose())) e.preventDefault();
  });
