import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import { shared } from "../vite.shared.ts";

export default defineConfig({
  ...shared,
  root: fileURLToPath(new URL(".", import.meta.url)),
  cacheDir: fileURLToPath(new URL("../node_modules/.vite-mock", import.meta.url)),
  server: {
    port: 1421,
    strictPort: true,
    host: "127.0.0.1",
    fs: { allow: [fileURLToPath(new URL("..", import.meta.url))] },
  },
  build: { outDir: fileURLToPath(new URL("../node_modules/.mock-dist", import.meta.url)), emptyOutDir: true },
});
