import { defineConfig } from "@playwright/test";

const PORT = 4178;
const baseURL = `http://127.0.0.1:${PORT}`;

export default defineConfig({
  testDir: "browser",
  testMatch: "*.pw.ts",
  workers: 1,
  timeout: 60_000,
  reporter: "list",
  use: { baseURL, channel: "chrome", viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2, colorScheme: "light" },
  webServer: { command: `node browser/server.ts --port ${PORT}`, url: `${baseURL}/api/session`, reuseExistingServer: false },
});
