import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath } from "node:url";

const daemon = process.env.STITHY_LISTEN ?? "127.0.0.1:7420";

const src = fileURLToPath(new URL("./src", import.meta.url));

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@/": `${src}/`,
    },
  },
  server: {
    port: 5173,
    // Keep the browser's Host so the daemon's Origin check sees one origin.
    proxy: { "/api": { target: `http://${daemon}`, ws: true, changeOrigin: false } },
  },
  build: { sourcemap: true, outDir: process.env.STITHY_WEB_OUT ?? "dist", emptyOutDir: true },
});
