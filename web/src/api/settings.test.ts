import { afterEach, describe, expect, it, vi } from "vitest";
import { changePassword, getSettings, revokeDevice } from "./settings";

afterEach(() => vi.unstubAllGlobals());

function stub(status: number, body?: unknown) {
  const fetchMock = vi.fn().mockResolvedValue(new Response(body === undefined ? null : JSON.stringify(body), { status }));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

describe("settings client", () => {
  it("gets settings", async () => {
    const f = stub(200, { password_managed: false, head: 3, devices: [] });
    expect((await getSettings()).head).toBe(3);
    expect(f.mock.calls[0]?.[0]).toBe("/api/settings");
  });

  it("revokes with DELETE and resolves undefined on 204", async () => {
    const f = stub(204);
    await expect(revokeDevice("0193-aa")).resolves.toBeUndefined();
    expect(f.mock.calls[0]?.[0]).toBe("/api/settings/devices/0193-aa");
    expect(f.mock.calls[0]?.[1].method).toBe("DELETE");
  });

  it("posts the password change as JSON", async () => {
    const f = stub(204);
    await expect(changePassword({ current: "zq-canary-old", new: "zq-canary-new" })).resolves.toBeUndefined();
    const init = f.mock.calls[0]?.[1];
    expect(f.mock.calls[0]?.[0]).toBe("/api/settings/password");
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body)).toEqual({ current: "zq-canary-old", new: "zq-canary-new" });
  });
});
