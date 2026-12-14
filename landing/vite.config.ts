import { defineConfig } from "vite";

export default defineConfig({
  base: "./",
  // Keep the site's prebundled dependencies separate from the desktop app.
  cacheDir: "node_modules/.vite",
  server: { host: "127.0.0.1", port: 1432, strictPort: true },
});
