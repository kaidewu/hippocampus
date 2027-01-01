import { expect, test, type Page } from "@playwright/test";
import { spawn, type ChildProcess } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const BINARY = fileURLToPath(new URL("../../target/debug/hippocampus", import.meta.url));
const PASSWORD = "abcdefghjkmnpqrstuvw";

let dir: string;
let running: ChildProcess | undefined;

async function start(port: number, tls: boolean): Promise<number> {
  const env: NodeJS.ProcessEnv = { ...process.env, HOME: dir, XDG_CONFIG_HOME: join(dir, "config"), XDG_DATA_HOME: join(dir, "share") };
  delete env.HIPPOCAMPUS_TLS;
  delete env.HIPPOCAMPUS_TLS_HOSTS;
  delete env.HIPPOCAMPUS_DATABASE_URL;
  const args = ["serve", "--cloud", "--addr", `127.0.0.1:${port}`, "--data-dir", join(dir, "data"), "--admin-password-file", join(dir, "password")];
  if (tls) args.push("--tls", "--tls-host", "cloud.lan");
  const child = spawn(BINARY, args, { env, stdio: ["ignore", "ignore", "pipe"] });
  running = child;
  const log: string[] = [];
  return new Promise((resolve, reject) => {
    createInterface({ input: child.stderr! }).on("line", (line) => {
      log.push(line);
      const served = /serving.* port=(\d+)/.exec(line) ?? /port=(\d+).*serving/.exec(line);
      if (served) resolve(Number(served[1]));
    });
    child.once("error", reject);
    child.once("exit", () => reject(new Error(`the service stopped:\n${log.join("\n")}`)));
  });
}

async function stop() {
  const child = running;
  running = undefined;
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  const exited = once(child, "exit");
  child.kill("SIGTERM");
  await exited;
}

async function signIn(page: Page, origin: string) {
  await page.goto(`${origin}/login`);
  await page.getByLabel("Admin password").fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page).toHaveURL(`${origin}/`);
  await page.reload();
  expect(await page.evaluate(async () => (await fetch("/api/session")).status)).toBe(200);
  await expect(page).toHaveURL(`${origin}/`);
}

test.beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "hippocampus-cloud-"));
  writeFileSync(join(dir, "password"), `${PASSWORD}\n`, { mode: 0o600 });
});

test.afterEach(async () => {
  await stop();
  rmSync(dir, { recursive: true, force: true });
});

// No logout: the Secure cookie left behind must not block the login over HTTP.
test("login works over HTTPS and again after going back to HTTP", async ({ page, context }) => {
  const port = await start(0, true);
  await signIn(page, `https://cloud.lan:${port}`);
  expect((await context.cookies()).map((cookie) => cookie.secure)).toEqual([true]);

  await stop();
  await start(port, false);
  await signIn(page, `http://cloud.lan:${port}`);
});
