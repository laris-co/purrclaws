import { Group } from "../runner";
import { ALPHA } from "./seed";

const ONE = "d4000000-0000-4000-8000-000000000001", AT_ITS_LIMIT = "d4000000-0000-4000-8000-000000000002";
const s = (id: string, what = "") => `/api/sessions/${id}${what}`;

/** the old backend could rename, fork and file only Claude Code's own transcripts: these answers show what that looks like */
export const claude = new Group("claude-code", "Sessions of Claude Code in an older home: a rename, a fork, a 304", [9], "claude")
  .get("list", "/api/sessions", { query: { dir: ALPHA }, mask: { "[].fileSize": "bytes" } })
  .get("messages", s(ONE), { note: "a saved recall stands after the message it was made for; the etag is the transcript's version" })
  .script("messages-unchanged", ["GET /api/sessions/:id"], async (x) => {
    const etag = (await x.get(s(ONE))).headers.get("etag") ?? "";
    return { "with the version it has": x.record(await x.get(s(ONE), { headers: { "if-none-match": etag } })), "with another": (await x.get(s(ONE), { headers: { "if-none-match": '"1-1-r0"' } })).status };
  }, "the page asks every few seconds: 304, no body")
  .get("status", s(ONE, "/status"))
  .get("health", s(ONE, "/health"), { note: "how full its context is, from its last answer" })
  .get("health-at-its-limit", s(AT_ITS_LIMIT, "/health"))
  .post("rename", s(ONE, "/rename"), { title: "  Fonts  " })
  .get("renamed", s(ONE, "/meta"))
  .get("messages-after-the-rename", s(ONE), { note: "the same messages, another etag" })
  .post("file", s(ONE, "/file"), { workspace: "demo-team" }, { note: "filed under the team's bot whose folder it ran in" })
  .post("fork", s(ONE, "/fork"), { title: "A copy", origin: "human", via: "web" }, { keep: { copy: "sessionId" } })
  .get("fork-meta", s("{copy}", "/meta"))
  .get("fork-messages", s("{copy}"))
  .get("table", "/api/sessions/table", { query: { refresh: 1 }, note: "the copy is there, titled, and filed like the one it was made from" })
  .get("list-after", "/api/sessions", { query: { dir: ALPHA }, mask: { "[].fileSize": "bytes" } });
