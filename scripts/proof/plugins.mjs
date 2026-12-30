// #12: Settings > Plugins on the Rust server: one on (Tailnet sign-in), two off, one that says what it lacks (Google).
export default async ({ page, open, shot, api }) => {
  const set = (id, body) =>
    page.evaluate(([id, body]) => fetch(`/api/plugin-library/${id}`, { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify(body) }).then((r) => r.status), [id, body]);
  await open("/plugins");
  await set("mqtt", { on: false });
  await set("cloudflare-tunnel", { on: false });
  await set("signin-google", { on: true });
  // the page as it is after the switches, not when it hears of them
  await page.waitForTimeout(1500);
  await page.reload();
  await page.getByText("Needs a look").waitFor();
  await shot("plugins", { clip: { x: 260, y: 60, width: 1100, height: 630 } });
  const all = (await api("/api/plugin-library")).plugins;
  console.log(all.map((p) => `${p.id}: ${p.on ? "on" : "off"}, ${p.status.state}${p.status.error ? ` (${p.status.error})` : ""}`).join("\n"));
};
