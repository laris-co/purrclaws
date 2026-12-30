import { Group } from "../runner";
import { ALPHA, BETA, NOTES } from "./seed";

export const settings = new Group("settings", "Settings, prefs, engines, credentials, reset", [6])
  .get("config", "/api/config")
  .get("prefs", "/api/prefs")
  .get("engines", "/api/engines")
  .get("engine-models", "/api/engines/thclaws/models")
  .get("engine-models-unknown", "/api/engines/nosuch/models")
  .get("engine-models-plugin-off", "/api/engines/hello/models")
  .get("omp-models", "/api/omp/models")
  .get("models-unknown-provider", "/api/models", { query: { auth: "provider:nosuch" } })
  .get("auth", "/api/auth")
  .get("auth-folder-allowed", "/api/auth", { query: { cwd: ALPHA }, note: "the folder's .envrc names a token and a gateway: names and hosts only, never a value" })
  .get("auth-folder-inside", "/api/auth", { query: { cwd: `${ALPHA}/web` } })
  .get("auth-folder-blocked", "/api/auth", { query: { cwd: BETA } })
  .get("auth-folder-plain", "/api/auth", { query: { cwd: NOTES } })
  .get("auth-folder-tilde", "/api/auth", { query: { cwd: "~/Code/notes" } })
  // ── writes ──
  .put("config-save", "/api/config", {
    defaultModel: "  zai/glm-5.4-air ", defaultArgs: "", orphanSeconds: 20.4, engine: "omp", defaultPermission: "acceptEdits", userPermission: "acceptEdits", nonsense: 1,
    plugins: { hello: { on: true } }, signin: { mode: "owner" },
    providers: [
      { id: "second", name: "Second", baseUrl: "https://second.example.com/v1", keyRef: "providers/second", models: { default: "s-1", opus: null, sonnet: "not a name!", other: "dropped" } },
      { id: "Bad Id", name: "Bad", baseUrl: "https://x.example.com", keyRef: "a" },
      { id: "plain", name: "Not https", baseUrl: "http://plain.example.com", keyRef: "a" },
      { id: "secret", name: "A key, not a name", baseUrl: "https://x.example.com", keyRef: "not a pass name" },
    ],
  }, { note: "keeps what it knows, drops bad values; plugin switches and the sign-in mode are not changed here" })
  .get("config-after", "/api/config")
  .get("engines-after", "/api/engines", { note: "the default engine comes first" })
  .get("pool-after", "/api/pool")
  .get("auth-after", "/api/auth")
  .put("config-odd-values", "/api/config", { orphanSeconds: 4, engine: "Not An Engine", defaultModel: "   ", userPermission: null, providers: [] })
  .put("config-no-such-claude", "/api/config", { claudePath: "/no/such/file" })
  .put("config-wrong-type", "/api/config", { defaultModel: 5 })
  .put("config-wrong-provider", "/api/config", { providers: "none" })
  .put("config-broken-json", "/api/config", undefined, { raw: "{" })
  .put("config-empty-body", "/api/config", undefined, { raw: "" })
  .put("prefs-save", "/api/prefs", {
    pinnedFolders: [NOTES], perm: { [ALPHA]: "bypassPermissions", [NOTES]: "nonsense" }, engine: { [ALPHA]: "Not Valid", [NOTES]: "cli" }, bots: { "oracle:new": { name: "New", color: "#fff" } }, archivedSessions: [],
  }, { note: "a field left out keeps its saved value; a permission or an engine that is none is dropped" })
  .get("prefs-after", "/api/prefs")
  .put("prefs-wrong-type", "/api/prefs", { pinnedSessions: "all" })
  .put("prefs-wrong-item", "/api/prefs", { pinnedSessions: [1] })
  .put("prefs-broken-json", "/api/prefs", undefined, { raw: "not json" })
  // ── start over ──
  .post("upload-before-reset", "/api/upload", undefined, { raw: "some bytes", query: { name: "a.txt", type: "text/plain" }, mask: { path: "a new file in uploads" } })
  .post("reset-nothing", "/api/reset", {})
  .post("reset-wrong-type", "/api/reset", { workspaces: "yes" })
  .post("reset", "/api/reset", { workspaces: true, prefs: true, uploads: true }, { note: "moved aside into a dated backup, nothing is deleted" })
  .get("workspaces-after-reset", "/api/workspaces")
  .get("prefs-after-reset", "/api/prefs")
  .get("config-after-reset", "/api/config")
  .post("reset-again", "/api/reset", { workspaces: true, prefs: true, uploads: true });
