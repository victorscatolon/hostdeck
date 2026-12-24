import { createPinia } from "pinia";
import { createApp, nextTick } from "vue";
import App from "./App.vue";
import { i18n } from "./i18n";
import { revealWindow } from "./lib/window";
import { useUi } from "./stores/ui";
import "./styles/main.css";

const app = createApp(App);
app.use(createPinia());
app.use(i18n);
const ui = useUi();
app.config.errorHandler = (e) => {
  console.error(e);
  ui.fail(e);
};
// Promessas de manipuladores de evento sem `catch` próprio chegam aqui.
window.addEventListener("unhandledrejection", (e) => {
  e.preventDefault();
  ui.fail(e.reason);
});
try {
  app.mount("#app");
} finally {
  // Mesmo com falha na montagem, uma janela com o erro é melhor que um app invisível.
  void nextTick(revealWindow);
}
