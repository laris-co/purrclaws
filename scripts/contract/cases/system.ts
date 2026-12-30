import { Group } from "../runner";
import { ALPHA, BETA, FIX, LOGIN, NOTES } from "./seed";

const qr = { mask: { qr: "an SVG picture of the link" } };
export const system = new Group("system", "This server, its machine and its neighbours", [6, 11])
  .get("info", "/api/info")
  .get("info-as-user", "/api/info", { as: "mai", note: "paths, uploads, charter and terminals are left out" })
  .get("peer", "/api/peer")
  .get("peer-this-machine", "/api/peer", { query: { machine: "TestBox" } })
  .get("peer-another", "/api/peer", { query: { machine: "OtherBox" } })
  .get("peers-no-tailscale", "/api/peers")
  .get("pool", "/api/pool")
  .get("pool-omp", "/api/pool/omp")
  .post("pool-release", "/api/pool/release", { sessions: [LOGIN, "not-an-id"] })
  .post("pool-release-empty", "/api/pool/release", undefined, { raw: "" })
  .post("pool-release-wrong-type", "/api/pool/release", { sessions: "all" })
  .get("working", "/api/working")
  .get("session-states", "/api/session-states")
  .get("repos", "/api/repos")
  .get("where", "/api/where", { query: { cwd: [ALPHA, FIX, `${ALPHA}/web`, BETA, NOTES, "{home}/not-there", "relative/path"] }, note: "a linked worktree is named, no branch is 'detached', a path that is not absolute is left out" })
  .get("where-nothing", "/api/where")
  // ── pairing a phone ──
  .get("pair", "/api/pair", qr)
  .get("pair-from-a-paired-phone", "/api/pair", { ...qr, as: "paired" })
  .post("pair-token", "/api/pair", {})
  .post("pair-token-from-away", "/api/pair", {}, { as: "paired" })
  .post("pair-wrong-type", "/api/pair", { renew: "yes" })
  .get("open-with-the-link", "/", { query: { pair: "contract-pair-token-made-up-0001", look: "claude" }, headers: { "x-forwarded-for": "203.0.113.9" }, note: "the token goes into a cookie and out of the address" })
  .get("open-with-a-wrong-link", "/api/info", { query: { pair: "wrong" }, as: "nobody" })
  .post("pair-renew", "/api/pair", { renew: true }, { mask: { token: "a new token" }, note: "unpairs every device" })
  .get("the-old-phone-after", "/api/me", { as: "paired" })
  // ── the audit log ──
  .get("audit", "/api/audit", { query: { limit: 4 }, note: "newest first, secrets masked; each case above that writes left a line" })
  .get("audit-all", "/api/audit", { pick: (rows: { action: string; status: number; who: string }[]) => rows.map((r) => `${r.action} -> ${r.status}, ${r.who}`) })
  .get("audit-wrong-limit", "/api/audit", { query: { limit: "many" } });
