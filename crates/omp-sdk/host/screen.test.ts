import { expect, test } from "bun:test";
import extension, { instead } from "./screen";

test("the chats go to the server, nothing with a ticket goes to Z.ai, the rest of the world is as it was", () => {
  const at = "http://127.0.0.1:4747/api/model/zai";
  expect(instead("https://api.z.ai/api/anthropic/v1/messages?beta=true", at)).toBe(`${at}/v1/messages?beta=true`);
  expect(instead("https://api.z.ai/api/coding/paas/v4/chat/completions", at)).toBe(`${at}/chat/completions`);
  expect(instead("https://api.z.ai/api/mcp/web_search_prime/mcp", at)).toBe(`${at}/other/api/mcp/web_search_prime/mcp`);
  for (const other of ["https://api.z.ai.evil.example/api/anthropic/v1/messages", "https://github.com/x", at]) expect(instead(other, at)).toBe(other);
});

test("a request in any form, with what it holds; without an address nothing changes", async () => {
  const real = globalThis.fetch;
  const seen: string[] = [];
  const server = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: async (r) => (seen.push(`${r.method} ${new URL(r.url).pathname} ${r.headers.get("x-api-key")} ${await r.text()}`), new Response("ok")) });
  const told: unknown[] = [];
  const pi = { registerProvider: (...a: unknown[]) => void told.push(a) };
  try {
    delete process.env.ZAI_BASE_URL;
    extension(pi);
    expect([globalThis.fetch === real, told.length]).toEqual([true, 0]);
    process.env.ZAI_BASE_URL = `http://127.0.0.1:${server.port}/zai/`;
    extension(pi);
    expect(told).toEqual([["zai", { baseUrl: `http://127.0.0.1:${server.port}/zai` }]]);
    const url = "https://api.z.ai/api/anthropic/v1/messages";
    const init = { method: "POST", headers: { "x-api-key": "pbm_1" }, body: "hi" };
    for (const [input, i] of [[url, init], [new URL(url), init], [new Request(url, init), undefined]] as const) expect(await (await fetch(input, i)).text()).toBe("ok");
    expect(seen).toEqual(Array(3).fill("POST /zai/v1/messages pbm_1 hi"));
    expect(typeof (globalThis.fetch as { preconnect?: unknown }).preconnect).toBe(typeof (real as { preconnect?: unknown }).preconnect);
  } finally {
    globalThis.fetch = real;
    delete process.env.ZAI_BASE_URL;
    server.stop(true);
  }
});
