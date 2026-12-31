// Model services (GET /api/model-services): where models besides GLM are asked. What the settings page and its test share.
export type Wire = "chat" | "messages";
export type Row = { id: string; name: string; wire: Wire; baseUrl: string; models?: string[]; shared?: boolean };
export type Offer = { id: string; name?: string; context?: number };
export type Service = Row & { state: "ready" | "no-list" | "no-key" | "refused" | "away"; said?: string; hasKey: boolean; keyFile: string; keyHow: string; offers: Offer[] };

/** the makers whose address is known: one click, and only the key is left to do */
export const MAKERS: Row[] = [
  { id: "anthropic", name: "Anthropic", wire: "messages", baseUrl: "https://api.anthropic.com" },
  { id: "openai", name: "OpenAI", wire: "chat", baseUrl: "https://api.openai.com/v1" },
];

export async function askServices<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(`/api/model-services${path}`, init);
  const v = (await r.json().catch(() => null)) as (T & { error?: string }) | null;
  if (!r.ok) throw new Error(v?.error ?? `HTTP ${r.status}`);
  return v as T;
}
export const putService = ({ id, name, wire, baseUrl, models = [], shared = false }: Row) =>
  askServices<Service>(`/${encodeURIComponent(id)}`, { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ name, wire, baseUrl, models, shared }) });

/** "The box upstairs" -> "the-box-upstairs", one that nobody has yet: what stands before the names of its models */
export function idFor(name: string, taken: string[]): string {
  const base = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 24).replace(/-+$/, "") || "own";
  for (let n = 1; ; n++) {
    const id = n === 1 ? base : `${base}-${n}`;
    if (!taken.includes(id)) return id;
  }
}
/** 262144 -> "262k", 1000000 -> "1M" */
export const size = (n: number) => (n >= 1_000_000 ? `${Math.floor(n / 1_000_000)}M` : `${Math.floor(n / 1000)}k`);
// what the server names another way already (engines/services.rs)
export const TAKEN = ["zai", "claude", "codex", "thclaws", "omp", "fake", "cli", "pool", "oneshot"];
