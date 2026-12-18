import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri expects a fixed port and needs the dev server reachable from the webview.
const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [react()],
  // Prevent Vite from clearing the screen so Rust/Tauri logs stay visible.
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // Don't watch the Rust source tree from the frontend dev server.
      ignored: ["**/src-tauri/**"],
    },
  },
  // Produce output the Tauri bundler picks up.
  build: {
    target: "es2021",
    minify: "esbuild",
    sourcemap: false,
  },
});
