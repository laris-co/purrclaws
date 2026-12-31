// `purrbot pair --new` says what it did to the link a person may still hold (issue #45).
import { rmSync } from "node:fs";
import { afterAll, expect, test } from "bun:test";
import { cli, standIn, tempDir } from "./stand-in";

const home = tempDir("pair");
const server = standIn({
  on: (path, { method }) => {
    if (path !== "/api/pair") return undefined;
    return method === "POST" ? { token: "made-up", port: 4747 } : { link: null, qr: null, port: 4747, here: true, container: true };
  },
});
afterAll(() => (server.stop(), rmSync(home, { recursive: true, force: true })));

test("a new code says that the old link is dead, and prints the new one", async () => {
  const r = await cli(["pair", "--new"], { url: server.url, home });
  expect(r.code).toBe(0);
  expect(r.out).toContain("the old link is dead now");
  expect(r.out).toContain("http://127.0.0.1:4747/?pair=made-up");
  expect(server.seen.find((x) => x.method === "POST")?.body).toEqual({ renew: true });
});
