import { defineConfig } from "@playwright/test";

// The real binary over HTTPS and HTTP. Needs `pnpm build` and then `cargo build`.
export default defineConfig({
  testDir: "browser",
  testMatch: "*.cloud.ts",
  workers: 1,
  timeout: 60_000,
  reporter: "list",
  use: {
    channel: "chrome",
    ignoreHTTPSErrors: true,
    launchOptions: { args: ["--host-resolver-rules=MAP cloud.lan 127.0.0.1"] },
  },
});
