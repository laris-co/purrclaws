// #9: the Sessions page, the chat list and a long talk, on the Rust server with made-up sessions (make-sessions.ts show).
// Routes of other parts that this build does not have yet (501) answer "nothing here", so the page can draw; what was
// answered that way is printed. Nothing about sessions is ever answered here.
const NOTHING = {
  "/api/herdr": [],
  "/api/me": { id: "local", login: "local", name: "This computer", role: "admin", how: "local" },
  "/api/approvals": [],
  "/api/workspaces": [{ id: "local", name: "This computer", kind: "local" }],
  "/api/bots/identities": {},
  "/api/debug/client": { ok: true },
};
export default async ({ page, open, shot, api }) => {
  const missing = new Set();
  await page.route("**/api/**", async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (!(path in NOTHING)) return route.fallback();
    const r = await route.fetch();
    if (r.status() !== 501) return route.fulfill({ response: r });
    missing.add(path);
    return route.fulfill({ json: NOTHING[path] });
  });
  const LONG = "5e550063-0001-4000-8000-000000000063";
  // the terminals' part is a stub that answers an object where the page reads a list
  await page.route("**/api/info", async (route) => {
    const r = await route.fetch();
    const info = await r.json();
    if (Array.isArray(info.terminals)) return route.fulfill({ response: r });
    missing.add("/api/info terminals");
    return route.fulfill({ json: { ...info, terminals: [] } });
  });
  await open("/sessions", 1500);
  await shot("sessions-page");
  await open("/", 1500);
  await shot("home");
  const t0 = Date.now();
  await open(`/s/${LONG}`, 0);
  await page.getByText("Step 400: look at").first().waitFor({ timeout: 20_000 });
  console.log(`the long talk is drawn after ${Date.now() - t0} ms`);
  await page.waitForTimeout(1500);
  await shot("long-talk");
  // a name given elsewhere: the page's list hears it on the event stream (it asks again at most every 30 s), no reload
  await open("/sessions", 1200);
  await api("/api/sessions/5e550001-0001-4000-8000-000000000001/rename", { method: "POST", body: { title: "Bigger opening hours" } });
  await page.getByText("Bigger opening hours").first().waitFor({ timeout: 40_000 });
  console.log("the new name is on the page without a reload");
  if (missing.size) console.log("not ported yet, answered with nothing:", [...missing].join(", "));
};
