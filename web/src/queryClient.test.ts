import { QueryObserver } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { ApiError, UnauthorizedError } from "./api/client";
import { createQueryClient, forgottenQueryOptions } from "./queryClient";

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

describe("forgotten records", () => {
  const seed = async (failWith: ApiError) => {
    const client = createQueryClient(() => {});
    client.setDefaultOptions({ queries: { retry: false } });
    let fail = false;
    const fetchB = () => (fail ? Promise.reject(failWith) : Promise.resolve({ name: "B" }));
    await client.fetchQuery({ queryKey: ["node", "b"], queryFn: fetchB });
    client.setQueryData(["node", "a"], { name: "A" });
    client.setQueryData(["node-documents", "a", "user"], { items: [] });
    client.setQueryData(["document", "a"], { text: "A" });
    client.setQueryData(["search", {}], { items: [] });
    client.setQueryData(["search-facets"], { clients: [] });
    client.setQueryData(["library", "entities", {}], { items: [] });
    client.setQueryData(["library", "documents", {}], { items: [] });
    client.setQueryData(["activity", {}], { pages: [] });
    client.setQueryData(["activity-facets"], { devices: [] });
    client.setQueryData(["conversations", {}], { items: [] });
    client.setQueryData(["conversation", "a"], { title: "A" });
    client.setQueryData(["relation", "n:a", "knows", "n:b"], { note: "A" });
    client.setQueryData(["dictionary", {}], { items: [] });
    client.setQueryData(["timeline", "memories", {}], { items: [] });
    client.setQueryData(["node-examples", "a"], { items: [] });
    const observer = new QueryObserver(client, { queryKey: ["node", "c"], queryFn: () => ({ name: "C" }) });
    const observerB = new QueryObserver(client, { queryKey: ["node", "b"], queryFn: fetchB });
    const unsubscribe = observer.subscribe(() => {});
    const unsubscribeB = observerB.subscribe(() => {});
    await vi.waitFor(() => expect(client.getQueryData(["node", "c"])).toBeDefined());
    fail = true;
    await client.refetchQueries({ queryKey: ["node", "b"] });
    unsubscribe();
    unsubscribeB();
    return client;
  };

  it("drops the payload and inactive cached records on 410", async () => {
    const client = await seed(new ApiError(410, null));
    expect(client.getQueryState(["node", "b"])?.status).toBe("error");
    expect(client.getQueryData(["node", "b"])).toBeUndefined();
    expect(client.getQueryData(["node", "a"])).toBeUndefined();
    expect(client.getQueryData(["node-documents", "a", "user"])).toBeUndefined();
    expect(client.getQueryData(["document", "a"])).toBeUndefined();
    expect(client.getQueryData(["node", "c"])).toBeDefined();
    expect(client.getQueryData(["search", {}])).toBeUndefined();
    expect(client.getQueryData(["search-facets"])).toBeDefined();
    expect(client.getQueryData(["library", "entities", {}])).toBeUndefined();
    expect(client.getQueryData(["library", "documents", {}])).toBeUndefined();
    expect(client.getQueryData(["activity", {}])).toBeUndefined();
    expect(client.getQueryData(["activity-facets"])).toBeDefined();
    expect(client.getQueryData(["conversations", {}])).toBeUndefined();
    expect(client.getQueryData(["conversation", "a"])).toBeUndefined();
    expect(client.getQueryData(["relation", "n:a", "knows", "n:b"])).toBeUndefined();
    expect(client.getQueryData(["dictionary", {}])).toBeUndefined();
    expect(client.getQueryData(["timeline", "memories", {}])).toBeUndefined();
    expect(client.getQueryData(["node-examples", "a"])).toBeUndefined();
  });

  it.each([404, 500])("removes nothing on %i", async (status) => {
    const client = await seed(new ApiError(status, null));
    expect(client.getQueryData(["node", "a"])).toBeDefined();
    expect(client.getQueryData(["node-documents", "a", "user"])).toBeDefined();
    expect(client.getQueryData(["document", "a"])).toBeDefined();
    expect(client.getQueryData(["node", "b"])).toBeDefined();
    expect(client.getQueryData(["search", {}])).toBeDefined();
    expect(client.getQueryData(["library", "entities", {}])).toBeDefined();
    expect(client.getQueryData(["library", "documents", {}])).toBeDefined();
    expect(client.getQueryData(["activity", {}])).toBeDefined();
    expect(client.getQueryData(["conversations", {}])).toBeDefined();
    expect(client.getQueryData(["conversation", "a"])).toBeDefined();
  });
});

describe("forgotten registry", () => {
  const fail = async (client: ReturnType<typeof createQueryClient>, queryKey: string[], status: number) => {
    const queryFn = () => Promise.reject(new ApiError(status, null));
    await client.fetchQuery({ queryKey, queryFn, retry: false }).catch(() => undefined);
  };
  const forgotten = (client: ReturnType<typeof createQueryClient>) => client.getQueryData(forgottenQueryOptions.queryKey);

  it("records a node key once across repeated 410s and survives the purge", async () => {
    const client = createQueryClient(() => {});
    await fail(client, ["node", "abc123"], 410);
    await fail(client, ["node", "bea777"], 410);
    await fail(client, ["node", "abc123"], 410);
    expect(forgotten(client)).toEqual(["abc123", "bea777"]);
    expect(client.getQueryCache().find({ queryKey: forgottenQueryOptions.queryKey })?.gcTime).toBe(Infinity);
  });

  it("records a node key from a forgotten examples read", async () => {
    const client = createQueryClient(() => {});
    await fail(client, ["node-examples", "abc123"], 410);
    expect(forgotten(client)).toEqual(["abc123"]);
  });

  it("a 410 on a document removes inactive library entries", async () => {
    const client = createQueryClient(() => {});
    client.setQueryData(["library", "documents", {}], { items: [] });
    await fail(client, ["document", "abc123"], 410);
    expect(client.getQueryData(["library", "documents", {}])).toBeUndefined();
  });

  it("a 410 on a document removes other inactive documents", async () => {
    const client = createQueryClient(() => {});
    client.setQueryData(["document", "bbb222"], { text: "B" });
    await fail(client, ["document", "abc123"], 410);
    expect(client.getQueryData(["document", "bbb222"])).toBeUndefined();
  });

  it.each([
    [["node", "abc123"], 404],
    [["node-documents", "abc123"], 410],
    [["document", "abc123"], 410],
  ])("records nothing for %j with %i", async (queryKey, status) => {
    const client = createQueryClient(() => {});
    await fail(client, queryKey, status);
    expect(forgotten(client)).toBeUndefined();
  });
});
