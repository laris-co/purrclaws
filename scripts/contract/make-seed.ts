#!/usr/bin/env bun
// Writes the parts of test/contract/seed/home that nobody writes by hand: pictures, zips, the brain's number files, the
// very long session, and the people with their password hashes. Everything else in the seed is a text file: edit it there.
//   bun scripts/contract/make-seed.ts            what is missing or changed (the people stay as they are)
//   bun scripts/contract/make-seed.ts --people   new password hashes and a new passkey too
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { newPasskey } from "./passkey";
import { SEED_DIR } from "./paths";

const HOME = join(SEED_DIR, "home");
const out = (path: string, data: string | Uint8Array) => {
  const f = join(HOME, path);
  mkdirSync(dirname(f), { recursive: true });
  if (existsSync(f) && Buffer.compare(readFileSync(f), Buffer.from(data as Uint8Array)) === 0) return;
  writeFileSync(f, data);
  console.log(`wrote ${path}`);
};
const at = (iso: string) => Date.parse(iso);

// ── pictures: one dot each, in base64: a copy of this repo that leaves pictures out still has a whole home ──
const ORANGE = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\n";
const GREY = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=\n";
const REPO = "Code/github.com/demo-org/alpha-oracle";
out("Pictures/cat.png.b64", ORANGE);
out(`${REPO}/.purrbot/icon.png.b64`, ORANGE);
out(".config/purrbot/icons/beta.png.b64", GREY);

// ── zips: stored, not packed, with one fixed date ──
function zip(files: Record<string, string>): Uint8Array {
  const parts: Buffer[] = [], central: Buffer[] = [];
  let offset = 0;
  for (const [name, text] of Object.entries(files)) {
    const n = Buffer.from(name), d = Buffer.from(text), crc = Bun.hash.crc32(d);
    const h = Buffer.alloc(30);
    h.writeUInt32LE(0x04034b50, 0), h.writeUInt16LE(20, 4), h.writeUInt16LE(0x5d81, 12); // 2026-12-01
    h.writeUInt32LE(crc, 14), h.writeUInt32LE(d.length, 18), h.writeUInt32LE(d.length, 22), h.writeUInt16LE(n.length, 26);
    const c = Buffer.alloc(46);
    c.writeUInt32LE(0x02014b50, 0), c.writeUInt16LE(20, 4), c.writeUInt16LE(20, 6), c.writeUInt16LE(0x5d81, 14);
    c.writeUInt32LE(crc, 16), c.writeUInt32LE(d.length, 20), c.writeUInt32LE(d.length, 24), c.writeUInt16LE(n.length, 28), c.writeUInt32LE(offset, 42);
    parts.push(h, n, d), central.push(c, n);
    offset += h.length + n.length + d.length;
  }
  const dir = Buffer.concat(central), end = Buffer.alloc(22), count = Object.keys(files).length;
  end.writeUInt32LE(0x06054b50, 0), end.writeUInt16LE(count, 8), end.writeUInt16LE(count, 10), end.writeUInt32LE(dir.length, 12), end.writeUInt32LE(offset, 16);
  return Buffer.concat([...parts, dir, end]);
}
const TEAM = readFileSync(join(HOME, REPO, "team.yaml"), "utf8");
const OPENBOT = readFileSync(join(HOME, "Downloads/openbot-import.json"), "utf8");
out("Downloads/team.zip", zip({ "demo/readme.txt": "a team in a zip\n", "demo/team.yaml": TEAM }));
out("Downloads/two-teams.zip", zip({ "a/one.yaml": TEAM, "b/two.yaml": TEAM }));
out("Downloads/openbot.zip", zip({ "openbot-import.json": OPENBOT }));
out("Downloads/pictures.zip", zip({ "cat.svg": "<svg/>\n", "notes.txt": "no team in here\n" }));
out("Downloads/not-a-zip.zip", "this only says it is a zip\n");

// ── the brain, as maw brain leaves it: 12 memories in 3 rooms ──
const N = 12, K = 3;
const xyz = new Float32Array(N * 3), knn = new Uint32Array(N * K), cos = new Uint16Array(N * K), grp = new Uint32Array(N);
// the 16-bit float of a cosine that has few enough binary digits to be exact
const f16 = (v: number) => {
  const e = Math.floor(Math.log2(v));
  return ((e + 15) << 10) | Math.round((v / 2 ** e - 1) * 1024);
};
for (let i = 0; i < N; i++) {
  grp[i] = i % 3;
  xyz.set([i * 8 - 44, (i % 3) * 25.5, (i % 4) * -12.25], i * 3);
  for (let k = 0; k < K; k++) {
    knn[i * K + k] = (i + (k + 1) * 3) % N;
    cos[i * K + k] = f16(0.875 - k * 0.125);
  }
}
const BRAIN = `${REPO}/.brain`;
const bytes = (a: ArrayBufferView) => new Uint8Array(a.buffer, a.byteOffset, a.byteLength);
out(`${BRAIN}/xyz.f32`, bytes(xyz));
out(`${BRAIN}/knn.u32`, bytes(knn));
out(`${BRAIN}/knn_cos.f16`, bytes(cos));
out(`${BRAIN}/grp.u32`, bytes(grp));
const rooms = ["learnings", "retros", "logs"];
const memory = (i: number) => [i === 5 ? 0 : at("2026-11-20T00:00:00Z") + i * 864e5, 0, null, [[0, `${rooms[i % 3]} ${i}`, i === 4 ? "a long memory. ".repeat(60) : `Memory ${i} of ${rooms[i % 3]}.`, null], [1, "", `Its second part.`, null]]];
const json = (v: unknown) => JSON.stringify(v, null, 2) + "\n";
for (const s of [0, 1, 2]) out(`${BRAIN}/p/${s}.json`, JSON.stringify(Array.from({ length: Math.min(5, N - s * 5) }, (_, i) => memory(s * 5 + i))) + "\n");
out(`${BRAIN}/brain.json`, json({ name: "alpha", inputs: ["ψ"], last_build: { built: "2026-12-01T09:30:00+0700", points: N, total_seconds: 3.4 }, serve: { port: 4801 } }));
out(`${BRAIN}/meta.json`, json({ model: "demo-embedder", shard: 5, groups: rooms.map((title) => ({ title })) }));
out(`${BRAIN}/insight.json`, json({
  overview: {
    counts: { points: N, rooms: 3, links_unique: 18, embed_rate: null, total_seconds: 3.4 },
    first_day: "2026-11-20", last_day: "2026-12-01", active_days: 11, stats: { links_same_room: 0.75, random_same_room: 0.33 },
    top_rooms_by_chunks: [["learnings", 4], ["retros", 4], ["logs", 4]], noise_chunks: 1,
  },
  topics: [{ label: "login", keywords: ["login", "button", "form", "field", "name", "word", "left out"], chunks: 5 }, { label: "rollback", keywords: ["release"], chunks: 3 }],
}));

// ── a very long session ──
const LONG = "a1000000-0000-4000-8000-000000000002";
const uid = (n: number) => `c3000000-0000-4000-8000-${String(n).padStart(12, "0")}`;
{
  const cwd = `@HOME@/${REPO}`;
  let t = at("2026-12-07T02:00:00Z"), n = 2000;
  const rows: unknown[] = [{ type: "engine-session", engine: "thclaws", session: LONG, cwd, at: t }];
  const add = (role: "user" | "assistant", content: unknown, model?: string) => rows.push({ type: role, uuid: uid(++n), at: (t += 250), message: { role, content, ...(model ? { model } : {}) } });
  const text = (s: string) => [{ type: "text", text: s }];
  for (let i = 1; i <= 80; i++) {
    add("user", text(i === 1 ? "Go through the shop's pages one by one and say what each of them needs." : `Page ${i}, please.`));
    if (i % 4 === 0) {
      add("assistant", [{ type: "tool_use", id: `tc-${i}`, name: "Read", input: { path: `${cwd}/web/page-${i}.html` } }]);
      // one result far over the 4000 characters a page gets, in letters of three bytes
      add("user", [{ type: "tool_result", tool_use_id: `tc-${i}`, is_error: false, content: text(i === 40 ? "หน้าเว็บ ".repeat(900) : `page ${i}`) }]);
    }
    add("assistant", text(`Page ${i} needs ${i % 3 === 0 ? "nothing" : i % 3 === 1 ? "a title" : "a shorter text"}.`), "zai/glm-5.4");
  }
  out(`.purrbot/projects/@HOME-@-${REPO.replace(/[^A-Za-z0-9]/g, "-")}/${LONG}.jsonl`, rows.map((r) => JSON.stringify(r)).join("\n") + "\n");
}

// ── the people: made-up names, passwords and tokens (test/contract/people.json has them in clear) ──
const PEOPLE = join(SEED_DIR, "..", "people.json");
if (!existsSync(PEOPLE) || process.argv.includes("--people")) {
  const sha = (s: string) => createHash("sha256").update(s).digest("hex");
  const hash = (p: string) => Bun.password.hash(p, { algorithm: "argon2id" });
  const made = at("2026-12-01T00:00:00Z"), far = at("2099-01-01T00:00:00Z"), past = at("2026-12-02T00:00:00Z");
  const key = await newPasskey();
  const people = {
    about: "The made-up people of the test home, with their passwords and tokens in clear. Nothing here opens anything real.",
    ada: { login: "ada", password: "ada-made-up-password", token: "pbt_contract-ada-admin-made-up", cookie: "contract-ada-cookie-made-up" },
    mai: { login: "mai", password: "mai-made-up-password", token: "pbt_contract-mai-user-made-up", cookie: "contract-mai-cookie-made-up", passkey: { id: key.id, privateKey: key.privateKey } },
    kit: { login: "kit", password: "kit-made-up-password", token: "pbt_contract-kit-blocked-made-up", cookie: "contract-kit-cookie-made-up" },
    noi: { login: "noi@example.com" },
    fay: { login: "fay", invite: "pbi_contract-fay-invite-made-up" },
    old: { login: "old", invite: "pbi_contract-old-invite-made-up" },
    pair: readFileSync(join(HOME, ".config/purrbot/pair-token"), "utf8").trim(),
  };
  const token = (id: string, name: string, t: string, more = {}) => ({ id, name, hash: sha(t), createdAt: made, ...more });
  const user = (id: string, login: string, name: string, role: string, status: string, more = {}) => ({ id, login, name, role, status, via: "invite", invitedBy: "local", createdAt: made, tokens: [], passkeys: [], ...more });
  out(".config/purrbot/users.json", json({
    users: [
      user("u_ada000000001", "ada", "Ada", "admin", "approved", { password: await hash(people.ada.password), tokens: [token("t_ada00001", "laptop", people.ada.token)] }),
      user("u_mai000000002", "mai", "Mai", "user", "approved", {
        password: await hash(people.mai.password),
        tokens: [token("t_mai00001", "phone", people.mai.token, { lastUsed: at("2026-12-08T02:00:00Z") }), token("t_mai00002", "old laptop", "pbt_contract-never-used")],
        passkeys: [{ id: key.id, publicKey: key.publicKey, counter: 0, transports: ["internal"], name: "Mai's phone", createdAt: made }],
      }),
      user("u_kit000000003", "kit", "Kit", "user", "blocked", { password: await hash(people.kit.password), tokens: [token("t_kit00001", "tablet", people.kit.token)] }),
      user("u_noi000000004", "noi@example.com", "noi", "user", "pending", { via: "tailnet", invitedBy: undefined }),
      user("u_fay000000005", "fay", "Fay", "user", "approved", { invite: { hash: sha(people.fay.invite), expires: far } }),
      user("u_old000000006", "old", "Old", "user", "approved", { invite: { hash: sha(people.old.invite), expires: past } }),
      user("u_gus000000007", "gus@example.com", "Gus", "user", "approved", { via: "signin", invitedBy: undefined, links: [{ provider: "google", subject: "demo-subject-7", email: "gus@example.com", at: made }] }),
    ],
  }));
  const session = (user: string, how: string, expires = far) => ({ user, created: made, expires, how });
  out(".config/purrbot/user-sessions.json", json({
    [sha(people.ada.cookie)]: session("u_ada000000001", "password"),
    [sha(people.mai.cookie)]: session("u_mai000000002", "password"),
    [sha(people.kit.cookie)]: session("u_kit000000003", "password"),
    [sha("contract-expired-cookie")]: session("u_mai000000002", "password", past),
  }));
  writeFileSync(PEOPLE, json(people));
  console.log("wrote ../people.json");
}
