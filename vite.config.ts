// vite.config.ts
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite"; // NEU: Vite-Plugin importieren

const host = process.env.TAURI_DEV_HOST;

export default defineConfig(async () => ({
    // ACHTUNG: Das Plugin wird hier hinzugefügt
    plugins: [react(), tailwindcss()],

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
            ignored: ["**/src-tauri/**"],
        },
    },
}));