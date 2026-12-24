import { defineConfig } from "vitest/config";
import { shared } from "./vite.shared.ts";

export default defineConfig({
  ...shared,
  test: { environment: "happy-dom", include: ["src/**/*.test.ts", "dev/**/*.test.ts"], css: true },
});
