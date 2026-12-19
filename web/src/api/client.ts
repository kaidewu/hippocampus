import type { ErrorBody } from "../types/api";

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly body: ErrorBody | null,
  ) {
    super(body?.error ?? `HTTP ${status}`);
    this.name = "ApiError";
  }
}

export class UnauthorizedError extends ApiError {
  constructor(body: ErrorBody | null) {
    super(401, body);
    this.name = "UnauthorizedError";
  }
}

async function readErrorBody(res: Response): Promise<ErrorBody | null> {
  try {
    const parsed: unknown = await res.json();
    if (parsed && typeof parsed === "object" && typeof (parsed as ErrorBody).error === "string") {
      return parsed as ErrorBody;
    }
  } catch {
    // body absent or not JSON
  }
  return null;
}

export async function apiFetch<T>(path: string, init: { method?: string; body?: unknown } = {}): Promise<T> {
  const hasBody = init.body !== undefined;
  const res = await fetch(path, {
    method: init.method ?? "GET",
    credentials: "same-origin",
    headers: hasBody ? { "Content-Type": "application/json" } : undefined,
    body: hasBody ? JSON.stringify(init.body) : undefined,
  });
  if (!res.ok) {
    const body = await readErrorBody(res);
    throw res.status === 401 ? new UnauthorizedError(body) : new ApiError(res.status, body);
  }
  return res.status === 204 ? (undefined as T) : ((await res.json()) as T);
}
