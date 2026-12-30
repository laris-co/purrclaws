import { people as P } from "../people";
import { Group, type Row } from "../runner";
import { LOGIN } from "./seed";

const text = (body: unknown) => (typeof body === "string" ? body.split("\n") : body);
const pre = (origin: string) => ({ headers: { origin, "access-control-request-method": "PUT", "access-control-request-headers": "content-type, x-demo" } });
const GETS = ["/", "/api/me", "/api/config", "/api/sessions", `/api/sessions/${LOGIN}`, "/api/rooms/0a0b0c01", "/api/nope", "/openapi/json"];

export const shell = new Group("shell", "The page and its files, methods, other sites, the API document", [6])
  .get("page", "/")
  .get("page-of-the-app", "/team/demo-team", { note: "any other path is the page too: the app reads the address itself" })
  .get("page-as-user", "/", { as: "mai" })
  .script("a-built-file", ["* /*"], async (x) => {
    const index = await x.get("/");
    const file = /(?:src|href)="(\/assets\/[^"]+\.js)"/.exec(index.text)?.[1];
    if (!file) return { "the page names no /assets/ file": index.text.slice(0, 200) };
    x.keep("built-file", file); // each build of the page gives it another name
    return x.record(await x.get("{built-file}"), { pick: () => "a script" });
  }, "a file with a hash in its name never changes: kept for a year")
  .get("a-missing-built-file", "/assets/nothing-00000000.js", { note: "a 404, never the page: HTML as a script is a confusing error" })
  .get("a-plain-file", "/favicon.svg", { pick: () => "the picture" })
  .get("out-of-the-folder", "/..%2f..%2fpackage.json")
  .get("api-unknown", "/api/nope")
  .post("api-unknown-post", "/api/nope/nope", { a: 1 })
  .get("api-slash-at-the-end", "/api/info/")
  .put("api-wrong-method", "/api/info", {})
  .del("api-wrong-method-delete", "/api/sessions")
  .table("head", GETS.map((p): Row => ["HEAD", p]), { mask: { headers: "shown" }, note: "HEAD answers like GET, without the body" })
  .table("options", [["OPTIONS", "/api/config"], ["OPTIONS", "/"]], { mask: { headers: "shown" } })
  // ── the hosted pages ──
  .options("preflight-allowed-site", "/api/config", pre("https://site.example"))
  .options("preflight-other-site", "/api/config", pre("https://evil.example"))
  .get("allowed-site-reads", "/api/peer", { as: "site" })
  .put("allowed-site-writes", "/api/prefs", {}, { as: "site", pick: () => "the prefs" })
  .get("allowed-site-refused", "/api/me", { headers: { origin: "https://site.example", "x-forwarded-for": "203.0.113.9" }, note: "refused, but its page may read why" })
  .get("allowed-site-no-document", "/openapi/json", { as: "site" })
  .get("own-address", "/api/peer", { headers: { origin: "https://testbox.example", "x-forwarded-host": "testbox.example" } })
  .get("a-page-on-this-computer", "/api/peer", { headers: { origin: "http://localhost:5173" } })
  .get("origin-null", "/api/peer", { headers: { origin: "null" } })
  // ── before anybody is signed in ──
  .get("sign-in-page", "/", { as: "nobody", pick: text })
  .get("sign-in-page-after-a-stale-cookie", "/team", { as: "old-cookie", pick: (b) => (String(b).includes("<h2") ? "the sign-in page" : b) })
  .get("waiting-page", "/", { as: "noi", pick: text })
  .get("not-allowed-page", "/", { headers: { "x-forwarded-for": "203.0.113.9", "tailscale-user-login": "kit" }, pick: text })
  .get("invite-page", "/", { as: "nobody", query: { invite: P.fay.invite }, pick: text })
  .get("invite-page-too-old", "/", { as: "nobody", query: { invite: P.old.invite }, pick: text })
  // ── the API document ──
  .get("document", "/openapi/json", { pick: (d) => ({ openapi: d.openapi, title: d.info?.title, tags: d.tags?.map((t: { name: string }) => t.name), operations: Object.entries(d.paths ?? {}).flatMap(([p, ms]) => Object.keys(ms as object).map((m) => `${m.toUpperCase()} ${p}`)).sort() }), note: "the whole of it is docs/contract/openapi.json" })
  .get("document-page", "/openapi", { pick: (b) => (/<title>purr\w+ API<\/title>/.test(String(b)) ? "a page that shows the document" : b) });
