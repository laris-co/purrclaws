import { Group } from "../runner";
import { ALPHA, BETA, CHARTER, FIX, LONG, NOTES, OMP } from "./seed";

const PNG = Uint8Array.from(Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64"));
const staged = { mask: { path: "a new file in uploads" } };

export const files = new Group("files", "Pictures named in a reply, uploads, GitHub links", [9])
  .get("picture", "/api/file", { query: { path: "{home}/Pictures/cat.png" } })
  .get("picture-svg", "/api/file", { query: { path: "~/Pictures/cat.svg" } })
  .get("not-a-picture", "/api/file", { query: { path: "{home}/Pictures/notes.txt" } })
  .get("no-such-picture", "/api/file", { query: { path: "{home}/Pictures/dog.png" } })
  .get("no-path", "/api/file")
  .get("too-big", "/api/file", { query: { path: "{home}/Pictures/huge.png" } })
  .post("upload", "/api/upload", undefined, { raw: PNG, query: { name: "my shot (1).png", type: "image/png" }, keep: { upload: "path" }, note: "the raw bytes are the body" })
  .get("upload-is-there", "/api/file", { query: { path: "{upload}" } })
  .post("upload-no-name", "/api/upload", undefined, { raw: "hello", ...staged })
  .post("upload-long-name", "/api/upload", undefined, { raw: "hello", query: { name: `../../${"a".repeat(90)}.txt`, type: "text/plain" }, ...staged })
  .post("upload-as-user", "/api/upload", undefined, { raw: "hers", query: { name: "x.txt" }, as: "mai", ...staged })
  .post("upload-empty", "/api/upload", undefined, { raw: "" })
  .script("upload-too-big", ["POST /api/upload"], async (x) => x.record(await x.call("POST", "/api/upload", undefined, { raw: new Uint8Array(20 * 1024 * 1024 + 1) })), "20 MB and one byte")
  .post("github", "/api/github", { paths: [ALPHA, `${ALPHA}/web/index.html`, `${ALPHA}/web`, `${FIX}/README.md`, BETA, `${BETA}/src/count.ts`, CHARTER, NOTES, "{home}/not-there"] }, { note: "a folder is /tree/, a file /blob/, no branch is HEAD; null outside a GitHub repo" })
  .post("github-nothing", "/api/github", {})
  .post("github-wrong-type", "/api/github", { paths: "all" })
  .post("github-broken-json", "/api/github", undefined, { raw: "" });

export const proof = new Group("proof", "What each turn ran on and how long it took", [9])
  .get("proof", "/api/proof", { note: "newest first; a turn's end is folded into its start" })
  .get("proof-limit", "/api/proof", { query: { limit: 2 } })
  .get("proof-wrong-limit", "/api/proof", { query: { limit: "all" } })
  .get("started-in-a-subfolder", "/api/proof/started", { query: { dir: `${ALPHA}/web` } })
  .get("started-at-the-root", "/api/proof/started", { query: { dir: ALPHA } })
  .get("started-nowhere", "/api/proof/started")
  .post("run-wrong-type", "/api/proof/run", { token: 1 }, { note: "the good case would start real engines: not asked" })
  .get("timings", "/api/timings", { note: "wait = started - queued, wake = first word - started, work = ended - first word" })
  .get("timings-limit", "/api/timings", { query: { limit: 1 } })
  .get("timings-since", "/api/timings", { query: { since: Date.parse("2026-12-07T00:00:00Z") } })
  .get("timings-of-a-folder", "/api/timings", { query: { oracle: "WEB" } })
  .get("timings-wrong-since", "/api/timings", { query: { since: "yesterday" } })
  .table("status-uses-it", [["GET", `/api/sessions/${LONG}/status`], ["GET", `/api/sessions/${OMP}/status`]]);
