// The pairing gate: who reaches purrbot without pairing. Uses a throwaway pair token (its own PURRBOT_DATA_DIR), never the machine's.
import { beforeAll, describe, expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

let gate: typeof import("../../../server/http/pair");
beforeAll(async () => {
  process.env.PURRBOT_DATA_DIR = mkdtempSync(join(tmpdir(), "purr-pair-"));
  process.env.PURRBOT_TAILNET_USERS = "owner@example.com";
  gate = await import("../../../server/http/pair");
});

const req = (path: string, headers: Record<string, string> = {}) => new Request(`http://127.0.0.1:4747${path}`, { headers });
const run = (r: Request, ip = "127.0.0.1") => gate.pairGate(r, new URL(r.url), ip);
const tunnel = { "cf-ray": "8f00000000000000-SIN", "cf-connecting-ip": "203.0.113.9", "x-forwarded-for": "203.0.113.9" };

describe("pairing gate", () => {
  test("this computer goes straight in", () => {
    expect(run(req("/api/sessions"))).toBeNull();
  });

  test("the tailnet owner through tailscale serve goes in without pairing", () => {
    const owner = (host: string) => run(req("/api/sessions", { host, "x-forwarded-for": "198.51.100.5", "tailscale-user-login": "owner@example.com" }));
    expect(owner("box.example.ts.net")).toBeNull();
    expect(owner("box.example.ts.net:4748")).toBeNull();
  });

  test("another proxy in front (its name in PURRBOT_PAIR_BASE) names nobody: it passes on what a visitor claims", () => {
    process.env.PURRBOT_PAIR_BASE = "https://purr.example.org";
    const r = req("/api/sessions", { host: "purr.example.org", "x-forwarded-for": "198.51.100.5", "tailscale-user-login": "owner@example.com" });
    expect(run(r)?.status).toBe(401);
    expect(gate.fromServe(r)).toBe(false);
    delete process.env.PURRBOT_PAIR_BASE;
  });

  test("the login header under any other name is not tailscale serve's word (DNS rebinding)", () => {
    for (const host of ["evil.example:4747", "127.0.0.1:4747", "localhost:4747", "box.ts.net.evil.example", "ts.net", ""])
      expect(run(req("/api/sessions", { ...(host ? { host } : {}), "tailscale-user-login": "owner@example.com" }))?.status).toBe(401);
  });

  test("a Cloudflare tunnel visitor is remote, even though cloudflared connects from 127.0.0.1", () => {
    expect(gate.viaCloudflare(req("/", tunnel))).toBe(true);
    expect(gate.isRemote(req("/", { "cf-ray": "x" }), "127.0.0.1")).toBe(true);
    expect(run(req("/api/sessions", tunnel))?.status).toBe(401);
  });

  test("a tunnel visitor claiming the owner's tailnet login still has to pair", () => {
    const r = run(req("/api/sessions", { ...tunnel, "tailscale-user-login": "owner@example.com" }));
    expect(r?.status).toBe(401);
  });

  test("a browser at http://127.0.0.1 itself, against one behind a proxy (which cookies lose Secure)", () => {
    const at = (host: string, headers: Record<string, string> = {}) => gate.plainLoopback(req("/", { host, ...headers }));
    for (const host of ["127.0.0.1:4747", "localhost", "LOCALHOST:80", "[::1]:4747"]) expect(at(host)).toBe(true);
    for (const host of ["box.example.ts.net", "192.0.2.7:4747", "127.0.0.1.example.com", "localhost.example.com"]) expect(at(host)).toBe(false);
    expect(at("127.0.0.1:4747", { "x-forwarded-for": "198.51.100.5" })).toBe(false);
    expect(at("127.0.0.1:4747", { "tailscale-user-login": "owner@example.com" })).toBe(false);
    expect(at("127.0.0.1:4747", { "cf-ray": "x" })).toBe(false);
    expect(gate.withoutSecure("a=b; Path=/; HttpOnly; Secure; SameSite=Lax")).toBe("a=b; Path=/; HttpOnly; SameSite=Lax");
    expect(gate.withoutSecure("a=Secure; Path=/; Secure")).toBe("a=Secure; Path=/");
  });

  test("a paired device goes in through the tunnel", () => {
    const token = gate.pairToken();
    expect(run(req("/api/sessions", { ...tunnel, cookie: `purrbot_pair=${encodeURIComponent(token)}` }))).toBeNull();
    expect(run(req("/api/sessions", { ...tunnel, authorization: `Bearer ${token}` }))).toBeNull();
    expect(run(req("/api/sessions", { ...tunnel, authorization: "Bearer wrong" }))?.status).toBe(401);
  });
});
