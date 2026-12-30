// Who a request comes from. A header x-forwarded-for makes it a request from another computer.
import { readFileSync } from "node:fs";
import { PEOPLE } from "./paths";

type Person = { login: string; password: string; token: string; cookie: string; passkey: { id: string; privateKey: never } };
export const people = JSON.parse(readFileSync(PEOPLE, "utf8")) as { ada: Person; mai: Person; kit: Person; noi: { login: string }; fay: { invite: string }; old: { invite: string }; pair: string };

const away = { "x-forwarded-for": "203.0.113.9" };
/** as "tailscale serve" hands a request on: by the tailnet's own name for this machine (made up), with who asks */
export const tailnet = (login: string) => ({ ...away, host: "testbox.example.ts.net", "tailscale-user-login": login });
const bearer = (t: string) => ({ authorization: `Bearer ${t}` });
export const WHO = {
  local: { say: "this computer (admin)", headers: {} },
  ada: { say: "Ada, an admin, by API token", headers: bearer(people.ada.token) },
  mai: { say: "Mai, role user, by API token", headers: bearer(people.mai.token) },
  "mai-cookie": { say: "Mai, signed in with a cookie", headers: { ...away, cookie: `purrbot_user=${people.mai.cookie}` } },
  kit: { say: "Kit, blocked, by API token", headers: bearer(people.kit.token) },
  noi: { say: "Noi, a tailnet login that waits for approval", headers: tailnet(people.noi.login) },
  owner: { say: "the tailnet owner", headers: tailnet("owner@example.com") },
  paired: { say: "a paired phone", headers: { ...away, ...bearer(people.pair) } },
  nobody: { say: "somebody on another computer, not signed in", headers: away },
  tunnel: { say: "a visitor through a Cloudflare tunnel who claims to be the owner", headers: { ...tailnet("owner@example.com"), "cf-ray": "0000", "cf-connecting-ip": "203.0.113.77" } },
  "wrong-token": { say: "an API token nobody has", headers: bearer("pbt_nobody-has-this-one") },
  "junk-auth": { say: "an Authorization that is none", headers: { authorization: "Basic anVuazpqdW5r" } },
  "old-cookie": { say: "a sign-in cookie that is over", headers: { cookie: "purrbot_user=contract-expired-cookie" } },
  foreign: { say: "a page of another site, on this computer", headers: { origin: "https://evil.example" } },
  site: { say: "the allowed hosted page, on this computer", headers: { origin: "https://site.example" } },
} satisfies Record<string, { say: string; headers: Record<string, string> }>;
export type Who = keyof typeof WHO;

/** what no answer may ever hold: every key and password hash of the test home */
export const SECRETS = ["contract-glm-key-made-up", "contract-claude-token-made-up", "contract-provider-key-made-up", "contract-google-secret-made-up", "contract-envrc-token-made-up", "$argon2id$"];
