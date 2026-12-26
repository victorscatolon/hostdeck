import { createPinia } from "pinia";
import { createApp, nextTick } from "vue";
import App from "./App.vue";
import { i18n } from "./i18n";
import { markPlatform } from "./lib/platform";
import { revealWindow } from "./lib/window";
import { useUi } from "./stores/ui";
import "./styles/main.css";

markPlatform();
const app = createApp(App);
app.use(createPinia());
app.use(i18n);
const ui = useUi();
app.config.errorHandler = (e) => {
  console.error(e);
  ui.fail(e);
};
// Promises of event handlers without their own `catch` arrive here.
window.addEventListener("unhandledrejection", (e) => {
  e.preventDefault();
  ui.fail(e.reason);
});
try {
  app.mount("#app");
} finally {
  // Even if mounting fails, a window with the error is better than an invisible app.
  void nextTick(revealWindow);
}
