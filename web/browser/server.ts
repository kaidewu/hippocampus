// Review server: built UI plus invented API answers. Never proxies, never reads real data.
import { readFileSync, readdirSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { networkInterfaces } from "node:os";
import { extname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { answer, dense, empty, small, type Dataset } from "./fixture.ts";

const DATASETS: Record<string, () => Dataset> = { dense, small, empty };
const DEFAULT_DIST = fileURLToPath(new URL("../dist", import.meta.url));
const MIME: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript",
  ".css": "text/css",
  ".woff2": "font/woff2",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ico": "image/x-icon",
};

// Requests are looked up in this table and never turned into a filesystem path.
function loadDist(dist: string): Map<string, Buffer> {
  const files = new Map<string, Buffer>();
  for (const entry of readdirSync(dist, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const path = join(entry.parentPath, entry.name);
    files.set(`/${relative(dist, path).split(sep).join("/")}`, readFileSync(path));
  }
  if (!files.has("/index.html")) throw new Error(`no index.html in ${dist}`);
  return files;
}

export interface ServerOptions {
  dist?: string;
  host?: string;
  port?: number;
  data?: string;
}

export function startServer({ dist = DEFAULT_DIST, host = "127.0.0.1", port = 4179, data = "dense" }: ServerOptions = {}): Promise<Server> {
  const build = DATASETS[data];
  if (!build) throw new Error(`unknown data set ${data}; use ${Object.keys(DATASETS).join(", ")}`);
  const dataset = build();
  const files = loadDist(dist);
  const server = createServer((req, res) => {
    const send = (status: number, type: string, body: string | Buffer) => {
      res.writeHead(status, { "Content-Type": type, "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" });
      res.end(body);
    };
    const notFound = () => send(404, "application/json", JSON.stringify({ error: "not found" }));
    const [path = "", query] = (req.url ?? "").split("?", 2);
    if (req.method !== "GET" || !path.startsWith("/")) return notFound();
    if (path === "/api" || path.startsWith("/api/")) {
      const body = answer(dataset, path, new URLSearchParams(query));
      return body === undefined ? notFound() : send(200, "application/json", JSON.stringify(body));
    }
    const file = files.get(path);
    if (file) return send(200, MIME[extname(path)] ?? "application/octet-stream", file);
    if (path.startsWith("/assets/")) return notFound();
    send(200, MIME[".html"]!, files.get("/index.html")!);
  });
  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, host, () => resolve(server));
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { values } = parseArgs({
    options: { host: { type: "string" }, port: { type: "string" }, data: { type: "string" }, dist: { type: "string" } },
  });
  const port = Number(values.port ?? 4179);
  await startServer({ ...values, port });
  const lan = Object.values(networkInterfaces())
    .flatMap((list) => list ?? [])
    .filter((i) => i.family === "IPv4" && !i.internal);
  const urls = values.host === "0.0.0.0" ? lan.map((i) => `http://${i.address}:${port}/graph`) : [];
  console.log(["Invented data only.", `http://127.0.0.1:${port}/graph`, ...urls].join("\n"));
}
