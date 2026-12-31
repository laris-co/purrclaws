// Whom omp's web search asks when its Z.ai "key" is a ticket of this server, as in the host (crates/omp-sdk/host/host.ts).
// In a purrclaws image, no model call:
//
//   docker run -i --rm -u purr --entrypoint sh <image> -c 'cat > /tmp/s.ts; PI_CODING_AGENT_DIR=/tmp/a bun /tmp/s.ts' \
//     < scripts/proof/omp-search.ts            (--network none shows every service it would try)
const pkg = "/opt/omp/node_modules/@oh-my-pi/pi-coding-agent/src";
const asked = new Set<string>();
const real = globalThis.fetch;
globalThis.fetch = Object.assign((input: string | URL | Request, init?: RequestInit) => {
  asked.add(new URL(input instanceof Request ? input.url : String(input)).host);
  return real(input, init);
}, real);
const sdk = await import(`${pkg}/index.ts`);
const { resolveRoleChain } = await import(`${pkg}/config/model-resolver.ts`);
const { roleCandidatePool } = await import(`${pkg}/config/model-roles.ts`);
const { runSearchQuery } = await import(`${pkg}/web/search/index.ts`);
await sdk.Settings.init({ inMemory: true }); // its command line path reads the global ones
const settings = sdk.Settings.isolated({ "retry.modelFallback": false });
const auth = await sdk.AuthStorage.create(":memory:");
auth.keys.setRuntime("zai", "pbm_made-up-ticket");
const registry = new sdk.ModelRegistry(auth, "/tmp/a/models.yml", { settings, cacheDbPath: "/tmp/models.db" });
registry.registerProvider("zai", { baseUrl: "http://127.0.0.1:4747/api/model/zai" });
const sessionModel = registry.find("zai", "glm-5.4");
const chain = resolveRoleChain("web", settings, roleCandidatePool("web", settings, registry));
console.log(`omp ${sdk.VERSION}, web search tries:`, chain.map((c: { model: { id: string } }) => c.model.id).join(" "));
// the second time the model names Z.ai itself
for (const provider of [undefined, "zai"]) {
  asked.clear();
  const r = await runSearchQuery({ query: "what is a cat purr", ...(provider ? { provider } : {}) }, { authStorage: auth, modelRegistry: registry, sessionModel });
  console.log(`\nprovider ${provider ?? "not named"}. asked: ${[...asked].join(" ")}`);
  console.log(`Z.ai asked: ${[...asked].some((h) => h.endsWith("z.ai")) ? "YES" : "no"}`);
  console.log(r.content[0].text.replace(/\n+/g, " ").slice(0, 200));
}
process.exit(0);
