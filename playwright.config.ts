import { defineConfig } from "@playwright/test";

const port = Number(process.env.OSSI_TEST_PORT ?? 1431);
const baseURL = `http://127.0.0.1:${port}`;

export default defineConfig({
  testDir: "./tests/ui",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  reporter: "list",
  use: {
    baseURL,
    viewport: { width: 1120, height: 720 },
    ...(process.env.PLAYWRIGHT_CHANNEL === "bundled"
      ? {}
      : { channel: process.env.PLAYWRIGHT_CHANNEL || "msedge" }),
    trace: "retain-on-failure",
  },
  webServer: {
    command: `npx vite --host 127.0.0.1 --port ${port} --strictPort`,
    url: `${baseURL}/tests/ui/harness.html`,
    reuseExistingServer: !process.env.CI,
    timeout: 30_000,
  },
});
