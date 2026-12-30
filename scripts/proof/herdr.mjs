// #11: the Live page, a team member woken from the Team page, and the same pages with no herdr. scripts/proof/make-herdr.sh
// made the panes and the team "cafe" before.
export default async ({ page, open, shot, api }) => {
  await page.addInitScript(() => localStorage.setItem("purrbot-workspace", "cafe"));
  const map = await api("/api/herdr/map?fresh=1");
  for (const s of map.sessions) console.log(s.name, s.running ? "runs" : "stopped", s.workspaces.map((w) => `${w.label}@${w.branch}: ${w.agents.map((a) => `${a.kind} ${a.status}`).join(", ") || "-"}`).join(" | "));
  await open("/herdr", 2500);
  if (map.note) return shot("no-herdr", { clip: { x: 260, y: 0, width: 1100, height: 420 } });
  await page.getByRole("button", { name: /^herdr sessions/ }).click();
  await page.waitForTimeout(300);
  for (const b of await page.locator("button:has(svg.lucide-chevron-right)").all()) if (/workspace/.test(await b.innerText())) await b.click();
  await page.waitForTimeout(400);
  await shot("live");

  await open("/team", 1500);
  const wake = page.waitForResponse((r) => r.url().includes("/bots/mali/wake"), { timeout: 60_000 });
  const card = page.locator("div", { hasText: "Mali" }).filter({ has: page.getByRole("button", { name: "Open", exact: true }) }).last();
  await card.getByRole("button", { name: "Open", exact: true }).click();
  console.log("wake:", JSON.stringify(await (await wake).json()));
  await page.waitForTimeout(2500);
  await shot("woken");
};
