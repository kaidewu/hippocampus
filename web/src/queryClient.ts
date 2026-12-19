import { MutationCache, QueryCache, QueryClient } from "@tanstack/react-query";
import { ApiError, UnauthorizedError } from "./api/client";

const NO_RETRY = new Set([400, 401, 403, 404, 409, 410, 429]);

export function createQueryClient(onUnauthorized: () => void): QueryClient {
  const handle = (error: unknown) => {
    if (error instanceof UnauthorizedError) onUnauthorized();
  };
  return new QueryClient({
    queryCache: new QueryCache({ onError: handle }),
    mutationCache: new MutationCache({ onError: handle }),
    defaultOptions: {
      queries: {
        staleTime: 30_000,
        retry: (count, error) => count < 1 && !(error instanceof ApiError && NO_RETRY.has(error.status)),
      },
    },
  });
}
