import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// `npm run dev` serves the UI with hot reload and sends /api to a running app:
// SAC_PORT=7700 cargo run -p sac-inventory -- --headless, then SAC_API=http://127.0.0.1:7700 npm run dev
const api = process.env.SAC_API ?? "http://127.0.0.1:7700";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: { port: 1450, strictPort: true, proxy: { "/api": { target: api, changeOrigin: false }, "/ca.cer": api } },
  build: { target: "es2022", chunkSizeWarningLimit: 1500 },
  test: { environment: "jsdom", globals: true, include: ["src/**/*.test.{ts,tsx}"] },
});
