// For omp's own program in a terminal that purrclaws opens (`omp --extension <this file>`): Z.ai is asked through the server
// that opened it. omp has no variable for that (thClaws reads this one itself). ZAI_API_KEY beside it is a ticket that is
// worth something at that server only, and only while the terminal is open. The key itself is not in here.
const ZAI = "https://api.z.ai/";
const CHATS = ["https://api.z.ai/api/anthropic/", "https://api.z.ai/api/coding/paas/v4/"];

/** Where a request goes instead. What else omp asks Z.ai for (its web search, the quota) ends at the server, as not found: a
 *  ticket has no business elsewhere. */
export function instead(url: string, at: string): string {
  if (!url.startsWith(ZAI)) return url;
  const chat = CHATS.find((c) => url.startsWith(c));
  return chat ? `${at}/${url.slice(chat.length)}` : `${at}/other/${url.slice(ZAI.length)}`;
}

export default function (pi: { registerProvider(name: string, config: { baseUrl: string }): void }) {
  const at = process.env.ZAI_BASE_URL?.replace(/\/+$/, "");
  if (!at) return;
  // for the models omp looks up from now on, its helpers' too
  pi.registerProvider("zai", { baseUrl: at });
  // the one of --model or of the session was looked up before any extension is there, with Z.ai's address in it
  const real = globalThis.fetch;
  const there = (input: string | URL | Request, init?: RequestInit) => {
    const url = input instanceof Request ? input.url : String(input);
    const to = instead(url, at);
    return real(to === url ? input : input instanceof Request ? new Request(to, input) : to, init);
  };
  globalThis.fetch = Object.assign(there, real); // Bun's own extras (preconnect) stay
}
