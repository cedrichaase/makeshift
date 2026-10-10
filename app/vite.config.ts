import { defineConfig } from "vitest/config";

// Tauri expects a fixed dev port and must see Rust errors in the terminal.
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
    // the example picker bundles the corpus from ../examples
    fs: { allow: [".."] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    // WKWebView on macOS 13+/iPadOS 16+ and current WebKitGTK all handle
    // ES2022 (top-level await is used by three/webgpu).
    target: "es2022",
    chunkSizeWarningLimit: 2000,
    sourcemap: false,
  },
  test: {
    environment: "node",
  },
});
