import { defineConfig } from "vite";
import solid from "@solidjs/vite-plugin";

// Tauri expects a fixed port and must not hide Rust errors. 1430, because AlphaTerm's dev server owns 1420.
export default defineConfig({
  plugins: [solid()],
  clearScreen: false,
  server: { port: 1430, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
  build: { target: "es2022", sourcemap: false },
});
