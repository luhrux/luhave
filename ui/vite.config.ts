import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// Tauri expects a fixed dev port and must not clear the terminal (Rust output).
export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 5183, strictPort: true },
  build: {
    target: ["es2022", "chrome120", "safari16"],
    sourcemap: false,
    // Fully offline app: no CDN, no remote assets.
    assetsInlineLimit: 0,
  },
});
