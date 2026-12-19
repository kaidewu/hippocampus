import { describe, expect, it } from "vitest";
import { ApiError, UnauthorizedError } from "./api/client";
import { createQueryClient } from "./queryClient";

type Retry = (count: number, error: unknown) => boolean;

const retry = createQueryClient(() => {}).getDefaultOptions().queries?.retry as Retry;

describe("query retry policy", () => {
  it.each([400, 404, 409, 410])("does not retry %i", (status) => {
    expect(retry(0, new ApiError(status, null))).toBe(false);
  });

  it("does not retry unauthorized", () => {
    expect(retry(0, new UnauthorizedError(null))).toBe(false);
  });

  it("retries a 500 once", () => {
    expect(retry(0, new ApiError(500, null))).toBe(true);
    expect(retry(1, new ApiError(500, null))).toBe(false);
  });
});
