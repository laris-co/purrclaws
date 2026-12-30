import { register, assert, type Passkey } from "../passkey";
import { people as P, WHO } from "../people";
import { Group, type Answer, type Ctx } from "../runner";
import { newPasskey } from "../passkey";

const ORIGIN = "https://testbox.example", RP = "testbox.example";
const cookie = (a: Answer) => (a.headers.get("set-cookie") ?? "").split(";")[0];
const away = WHO.nobody.headers;
// what a browser needs of the passkey options; which other keys and hints a library offers is its own business
const options = (b: any) => (b?.error ? b : {
  rp: b.rp, rpId: b.rpId, user: b.user, attestation: b.attestation, userVerification: b.userVerification, authenticatorSelection: b.authenticatorSelection,
  excludeCredentials: b.excludeCredentials?.map((c: { id: string; type: string }) => ({ id: c.id, type: c.type })),
  "a challenge": /^[\w-]{22,}$/.test(b.challenge ?? ""), ...(b.pubKeyCredParams ? { "takes ES256": b.pubKeyCredParams.some((p: { alg: number }) => p.alg === -7) } : {}),
});
// macOS has a sandbox for a user's turn, a Linux box has one when bubblewrap is there: not the contract's to say
const sandbox = { mask: { sandbox: "yes or no, by machine" } };

export const people = new Group("people", "Who I am, my password, tokens and passkeys; the admin's People page", [6])
  .table("me", (["local", "ada", "mai", "mai-cookie", "owner", "paired", "noi"] as const).map((as) => ["GET", "/api/me", undefined, { as }]), { note: "who a request is, by how it came in" })
  .get("users", "/api/users")
  // ── my own things ──
  .get("tokens", "/api/me/tokens", { as: "mai" })
  .get("tokens-local", "/api/me/tokens", { note: "this computer is no person in users.json: nothing to list" })
  .post("token-new", "/api/me/tokens", { name: "  the CLI on my laptop " }, { as: "mai", keep: { "new-token": "token", "new-token-id": "meta.id" }, note: "the token is shown once" })
  .get("token-new-works", "/api/me", { headers: { authorization: "Bearer {new-token}" } })
  .del("token-revoke", "/api/me/tokens/{new-token-id}", { as: "mai" })
  .del("token-revoke-again", "/api/me/tokens/{new-token-id}", { as: "mai" })
  .get("token-revoked", "/api/me", { headers: { authorization: "Bearer {new-token}" } })
  .post("token-local", "/api/me/tokens", { name: "x" })
  .post("token-no-name", "/api/me/tokens", {}, { as: "mai" })
  .post("token-long-name", "/api/me/tokens", { name: "x".repeat(61) }, { as: "mai" })
  .get("passkeys", "/api/me/passkeys", { as: "mai" })
  .post("passkey-options", "/api/me/passkeys/options", undefined, { as: "mai", pick: options })
  .post("passkey-options-local", "/api/me/passkeys/options")
  .post("passkey-verify-nonsense", "/api/me/passkeys/verify", { name: "x", credential: { id: "x", response: { clientDataJSON: "x" } } }, { as: "mai" })
  .post("passkey-verify-wrong-type", "/api/me/passkeys/verify", { credential: "x" }, { as: "mai" })
  .script("passkey-add-and-remove", ["POST /api/me/passkeys/verify", "POST /api/me/passkeys/options", "GET /api/me/passkeys", "DELETE /api/me/passkeys/:id", "POST /api/auth/passkey/verify"], async (x) => {
    const key = await newPasskey();
    x.keep("a-new-passkey", key.id);
    const { challenge } = (await x.post("/api/me/passkeys/options", undefined, { as: "mai" })).json as { challenge: string };
    const answer = register(key, { challenge, rpId: RP, origin: ORIGIN });
    return {
      added: x.brief(await x.post("/api/me/passkeys/verify", { name: " Tablet ", credential: answer }, { as: "mai" })),
      "the same answer again": x.brief(await x.post("/api/me/passkeys/verify", { credential: answer }, { as: "mai" })),
      listed: x.brief(await x.get("/api/me/passkeys", { as: "mai" })),
      "signing in with it": x.brief(await passkeySignIn(x, key)),
      removed: x.brief(await x.del("/api/me/passkeys/{a-new-passkey}", { as: "mai" })),
      "removed again": x.brief(await x.del("/api/me/passkeys/{a-new-passkey}", { as: "mai" })),
      "signing in with it now": x.brief(await passkeySignIn(x, key)),
    };
  })
  .post("password-wrong-current", "/api/me/password", { current: "not it", password: "another-made-up-one" }, { as: "mai" })
  .post("password-too-short", "/api/me/password", { current: P.mai.password, password: "short" }, { as: "mai" })
  .post("password-too-long", "/api/me/password", { current: P.mai.password, password: "x".repeat(201) }, { as: "mai" })
  .post("password-local", "/api/me/password", { password: "another-made-up-one" })
  .post("password-missing", "/api/me/password", { current: "x" }, { as: "mai" })
  .post("password-change", "/api/me/password", { current: P.mai.password, password: "another-made-up-one" }, { as: "mai-cookie", note: "ends her other sign-ins and starts a new one here" })
  .get("password-changed-old-cookie", "/api/me", { as: "mai-cookie" })
  .get("password-changed-token", "/api/me", { as: "mai", note: "API tokens stay, unless revokeTokens is sent" })
  // ── the admin's page ──
  .get("users-settings", "/api/users/settings", sandbox)
  .put("users-settings-accept", "/api/users/settings", { userPermission: "acceptEdits" }, sandbox)
  .put("users-settings-back", "/api/users/settings", { userPermission: null }, sandbox)
  .put("users-settings-never-bypass", "/api/users/settings", { userPermission: "bypassPermissions" })
  .post("invite", "/api/users/invite", { login: "New.Person", name: "New Person", role: "user" }, { mask: { qr: "an SVG picture of the link" }, keep: { "new-person": "user.id" } })
  .post("invite-resets", "/api/users/invite", { login: "mai", role: "admin" }, { mask: { qr: "an SVG picture of the link" }, note: "a reset ends the old password, tokens, passkeys and sign-ins" })
  .get("invite-reset-token", "/api/me", { as: "mai" })
  .post("invite-bad-name", "/api/users/invite", { login: "no spaces please" })
  .post("invite-no-name", "/api/users/invite", {})
  .post("invite-bad-role", "/api/users/invite", { login: "x", role: "king" })
  .put("approve", "/api/users/u_noi000000004", { status: "approved", role: "user" })
  .get("approved", "/api/me", { as: "noi" })
  .put("rename", "/api/users/u_noi000000004", { name: "  Noi N. " })
  .put("block", "/api/users/u_ada000000001", { status: "blocked" }, { note: "tokens and passkeys go too" })
  .get("blocked-token", "/api/me", { as: "ada" })
  .put("unknown-person", "/api/users/u_nobody", { role: "user" })
  .put("bad-status", "/api/users/u_noi000000004", { status: "asleep" })
  .del("remove", "/api/users/{new-person}")
  .del("remove-again", "/api/users/{new-person}")
  .get("users-after", "/api/users")
  // ── what a bot remembers of people ──
  .get("bot-memory", "/api/bot-memory", { query: { ws: "demo-team", bot: "alpha-oracle" } })
  .get("bot-memory-last", "/api/bot-memory", { query: { ws: "demo-team", bot: "alpha-oracle", limit: 1 } })
  .get("bot-memory-none", "/api/bot-memory", { query: { ws: "demo-team", bot: "../../users" } })
  .get("bot-memory-no-bot", "/api/bot-memory", { query: { ws: "demo-team" } })
  .del("bot-memory-clear", "/api/bot-memory", { query: { ws: "demo-team", bot: "alpha-oracle" } })
  .get("bot-memory-cleared", "/api/bot-memory", { query: { ws: "demo-team", bot: "alpha-oracle" } })
  .del("bot-memory-clear-no-bot", "/api/bot-memory", { query: { ws: "demo-team" } });

/** ask for a challenge as somebody away and answer it with this key */
async function passkeySignIn(x: Ctx, key: Passkey, o: { origin?: string } = {}) {
  const { challenge } = (await x.post("/api/auth/passkey/options", undefined, { headers: away })).json as { challenge: string };
  return x.post("/api/auth/passkey/verify", await assert(key, { challenge, rpId: RP, origin: o.origin ?? ORIGIN }), { headers: away });
}

const google = { "x-forwarded-for": "203.0.113.9", "x-forwarded-host": "testbox.example" };
export const signin = new Group("signin", "Signing in and out: password, invite, passkey, a sign-in plugin, the sign-in modes", [6])
  .script("password-in-and-out", ["POST /api/auth/login", "POST /api/auth/logout", "GET /api/me"], async (x) => {
    const login = await x.post("/api/auth/login", { login: " MAI ", password: P.mai.password }, { headers: away });
    const me = { headers: { ...away, cookie: cookie(login) } };
    return {
      login: x.record(login),
      "then it is her": x.brief(await x.get("/api/me", me)),
      logout: x.record(await x.post("/api/auth/logout", undefined, me)),
      "and no longer": x.record(await x.get("/api/me", me)),
      "the page says sign in": x.brief(await x.get("/", me), { pick: title }),
    };
  })
  .post("wrong-password", "/api/auth/login", { login: "mai", password: "nope" }, { as: "nobody" })
  .post("unknown-name", "/api/auth/login", { login: "nobody-here", password: "nope" }, { as: "nobody", note: "the same words as a wrong password" })
  .post("blocked-person", "/api/auth/login", { login: "kit", password: P.kit.password }, { as: "nobody" })
  .post("no-password-yet", "/api/auth/login", { login: "fay", password: "" }, { as: "nobody" })
  .post("login-missing-field", "/api/auth/login", { login: "mai" }, { as: "nobody" })
  .post("login-long-field", "/api/auth/login", { login: "x".repeat(201), password: "x" }, { as: "nobody" })
  .post("login-broken-json", "/api/auth/login", undefined, { as: "nobody", raw: "login=mai" })
  .script("five-misses-then-wait", ["POST /api/auth/login"], async (x) => {
    const tries = [];
    for (let i = 0; i < 6; i++) tries.push(x.brief(await x.post("/api/auth/login", { login: "zed", password: `no ${i}` }, { headers: away })));
    return { tries, "another name still may": x.brief(await x.post("/api/auth/login", { login: "ada", password: P.ada.password }, { headers: away })) };
  }, "5 misses of one name from one address, then 15 minutes")
  .post("logout-nobody", "/api/auth/logout", undefined, { as: "nobody" })
  // ── an invite link ──
  .post("invite-short-password", "/api/auth/invite", { token: P.fay.invite, password: "short" }, { as: "nobody" })
  .post("invite-accept", "/api/auth/invite", { token: P.fay.invite, password: "fay-made-up-password" }, { as: "nobody" })
  .post("invite-twice", "/api/auth/invite", { token: P.fay.invite, password: "fay-made-up-password" }, { as: "nobody" })
  .post("invite-too-old", "/api/auth/invite", { token: P.old.invite, password: "old-made-up-password" }, { as: "nobody" })
  .post("invite-missing-field", "/api/auth/invite", { token: P.old.invite }, { as: "nobody" })
  // ── a passkey ──
  .post("passkey-options", "/api/auth/passkey/options", undefined, { as: "nobody", pick: options })
  .post("passkey-nonsense", "/api/auth/passkey/verify", { id: "x", response: { clientDataJSON: "x" } }, { as: "nobody" })
  .post("passkey-wrong-type", "/api/auth/passkey/verify", { id: "x" }, { as: "nobody" })
  .script("passkey-in", ["POST /api/auth/passkey/verify", "POST /api/auth/passkey/options"], async (x) => {
    const ok = await passkeySignIn(x, P.mai.passkey);
    return {
      "signed in": x.record(ok),
      "then it is her": x.brief(await x.get("/api/me", { headers: { ...away, cookie: cookie(ok) } })),
      "from another site's page": x.brief(await passkeySignIn(x, P.mai.passkey, { origin: "https://evil.example" })),
      "with a key nobody has": x.brief(await passkeySignIn(x, await newPasskey())),
    };
  })
  // ── a sign-in plugin (Google): turned on with a made-up client, never asked to finish ──
  .get("google-off", "/api/auth/signin/signin-google", { as: "nobody", pick: title })
  .get("google-back-without-a-start", "/api/auth/signin/signin-google/callback", { as: "nobody", query: { code: "x", state: "y" }, pick: title })
  .get("google-back-stopped", "/api/auth/signin/signin-google/callback", { as: "nobody", query: { error: "access_denied" }, pick: title })
  .get("google-back-too-long", "/api/auth/signin/signin-google/callback", { as: "nobody", query: { state: "y".repeat(201) } })
  .put("google-needs-settings", "/api/plugin-library/signin-google", { on: true }, { pick: (b) => ({ on: b.on, settings: b.settings }) })
  .script("google-start", ["GET /api/auth/signin/:id", "GET /api/auth/signin/:id/callback"], async (x) => {
    await x.put("/api/plugin-library/signin-google", { on: true, settings: { clientId: "1234-demo.apps.example.com", clientSecret: "google/demo-client-secret" } });
    for (let i = 0; i < 100; i++) {
      const { plugins } = (await x.get("/api/users/signin")).json as { plugins: { id: string; ready: boolean }[] };
      if (plugins.find((p) => p.id === "signin-google")?.ready) break;
      await Bun.sleep(50);
    }
    const start = await x.get("/api/auth/signin/signin-google", { headers: google });
    const to = new URL(start.headers.get("location") ?? "https://nowhere.example");
    const random = new Set(["state", "nonce", "code_challenge"]);
    const mine = { ...google, cookie: cookie(start) };
    return {
      status: start.status,
      "goes to": to.origin + to.pathname,
      with: Object.fromEntries([...to.searchParams].map(([k, v]) => [k, random.has(k) ? "<random>" : v])),
      "and a cookie for the way back": (x.record(start).headers as Record<string, unknown>)["set-cookie"],
      "the sign-in page has its button": (await x.get("/", { headers: away })).text.includes('href="/api/auth/signin/signin-google"'),
      "back with another state": x.brief(await x.get("/api/auth/signin/signin-google/callback", { headers: mine, query: { code: "x", state: "not-the-same" } }), { pick: title }),
      "back, but stopped there": x.brief(await x.get("/api/auth/signin/signin-google/callback", { headers: mine, query: { error: "access_denied", state: to.searchParams.get("state") ?? "" } }), { pick: title }),
      "from an address nobody can come back to": x.brief(await x.get("/api/auth/signin/signin-google", { headers: { ...away, host: "10.0.0.7:4747" } }), { pick: title }),
    };
  }, "signin/start of the plugin: where the browser is sent, with PKCE; nothing goes to Google here")
  // ── which ways in are open ──
  .get("mode", "/api/users/signin")
  .put("mode-unknown", "/api/users/signin", { mode: "x" })
  .put("mode-bad-admin", "/api/users/signin", { admins: ["boss@example.com", "not an e-mail"] })
  .put("mode-locks-you-out", "/api/users/signin", { mode: "owner" }, { as: "ada", note: "she came by API token, which 'owner only' closes" })
  .put("mode-no-password", "/api/users/signin", { mode: "nopassword", admins: ["Boss@Example.com", "boss@example.com", " two@example.com "] })
  .table("no-password", [
    ["POST", "/api/auth/login", { login: "mai", password: P.mai.password }], ["POST", "/api/auth/invite", { token: P.old.invite, password: "x" }],
    ["GET", "/api/me", undefined, { as: "mai" }], ["GET", "/api/me", undefined, { as: "noi" }], ["POST", "/api/users/invite", { login: "x" }, { as: "local" }],
  ], { as: "nobody" })
  .put("mode-owner", "/api/users/signin", { mode: "owner" })
  .table("owner-only", [
    ["POST", "/api/auth/login", { login: "mai", password: P.mai.password }], ["POST", "/api/auth/passkey/options"], ["GET", "/api/me", undefined, { as: "mai" }], ["GET", "/api/me", undefined, { as: "noi" }],
    ["GET", "/api/me", undefined, { as: "owner" }], ["GET", "/api/me", undefined, { as: "paired" }], ["GET", "/api/me", undefined, { as: "local" }], ["GET", "/api/me"],
  ], { as: "nobody" })
  .get("owner-only-page", "/", { as: "nobody", pick: title })
  .get("owner-only-page-tailnet", "/", { as: "noi", pick: title })
  .get("owner-only-google", "/api/auth/signin/signin-google", { as: "nobody", pick: title })
  .put("mode-everything", "/api/users/signin", { mode: "everything" });

/** a small page of the server's own: its heading and its words */
function title(body: unknown): unknown {
  if (typeof body !== "string") return body;
  const [, h = ""] = /<h2[^>]*>(.*?)<\/h2>/s.exec(body) ?? [];
  const said = body.replace(/^.*<\/h2>/s, "").replace(/<script.*?<\/script>|<style.*?<\/style>/gs, "").replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
  return { page: h, says: said };
}
