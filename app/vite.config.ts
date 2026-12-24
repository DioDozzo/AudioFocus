import { defineConfig } from "vite";
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;

export default defineConfig(() => ({

  clearScreen: false,
  build: {
    // The settings, and the small window with the volumes that opens from the icon on Windows
    rolldownOptions: { input: ["index.html", "volumes.html"] },
  },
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
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
