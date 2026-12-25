import { MutationCache, QueryCache, QueryClient, queryOptions, skipToken } from "@tanstack/react-query";
import { ApiError, UnauthorizedError } from "./api/client";

const NO_RETRY = new Set([400, 401, 403, 404, 409, 410, 429]);
const MAY_NAME_FORGOTTEN = new Set<unknown>(["search", "library", "document", "activity", "conversations", "conversation", "relation", "dictionary", "timeline"]);

/** Node keys the server reported as forgotten this session. Keys only, never names. */
export const forgottenQueryOptions = queryOptions({
  queryKey: ["forgotten"],
  queryFn: skipToken,
  initialData: [] as string[],
});

export function createQueryClient(onUnauthorized: () => void): QueryClient {
  const handle = (error: unknown) => {
    if (error instanceof UnauthorizedError) onUnauthorized();
  };
  const client: QueryClient = new QueryClient({
    queryCache: new QueryCache({
      onError: (error, query) => {
        handle(error);
        if (error instanceof ApiError && error.status === 410) {
          query.setState({ data: undefined });
          const [scope, key] = query.queryKey;
          if ((scope === "node" || scope === "node-examples") && typeof key === "string") {
            client.setQueryData<string[]>(forgottenQueryOptions.queryKey, (keys = []) =>
              keys.includes(key) ? keys : [...keys, key],
            );
          }
          client.removeQueries({
            type: "inactive",
            predicate: ({ queryKey: [first] }) => MAY_NAME_FORGOTTEN.has(first) || String(first).startsWith("node"),
          });
        }
      },
    }),
    mutationCache: new MutationCache({ onError: handle }),
    defaultOptions: {
      queries: {
        staleTime: 30_000,
        retry: (count, error) => count < 1 && !(error instanceof ApiError && NO_RETRY.has(error.status)),
      },
    },
  });
  client.setQueryDefaults(forgottenQueryOptions.queryKey, { gcTime: Infinity });
  return client;
}
