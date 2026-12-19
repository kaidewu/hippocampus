export function safeNext(next: unknown): string {
  if (typeof next !== "string" || !next.startsWith("/")) return "/search";
  if (next.startsWith("//") || next.startsWith("/\\")) return "/search";
  return next;
}
