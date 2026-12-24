import { defineConfig } from "vite";
import { shared } from "./vite.shared.ts";

export default defineConfig({
  ...shared,
  server: {
    port: 1420,
    strictPort: true,
    host: "127.0.0.1",
    watch: { ignored: ["**/src-tauri/**", "**/crates/**", "**/target/**"] },
  },
  build: {
    target: ["chrome111", "safari16.4"],
    // Fonts as files: `data:` would require loosening the CSP.
    assetsInlineLimit: 0,
    reportCompressedSize: false,
  },
});
