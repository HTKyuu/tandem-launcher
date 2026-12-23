import { defineConfig } from "vitest/config";
// @ts-expect-error type error without @types/node package
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(() => ({
  test: { environment: "jsdom" },
  plugins: [
    {
      // Vite writes its own script tag and drops the `blocking` in index.html.
      name: "keep-blocking",
      apply: "build" as const,
      transformIndexHtml: {
        order: "post" as const,
        handler: (html: string) =>
          html.replace('<script type="module"', '<script type="module" blocking="render"'),
      },
    },
  ],

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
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
