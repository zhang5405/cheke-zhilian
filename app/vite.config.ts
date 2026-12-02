import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
// @ts-expect-error type error without @types/node package
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [react()],

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available.
  //    1800, not the Tauri template's 1420: Windows (Hyper-V / WSL) reserves random blocks of ports at
  //    boot, and 1420 landed inside one ("listen EACCES"). If 1800 ever gets reserved too, run
  //    `netsh interface ipv4 show excludedportrange protocol=tcp`, pick a port outside every range
  //    and change it here and in src-tauri/tauri.conf.json (devUrl).
  server: {
    port: 1800,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1801,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
