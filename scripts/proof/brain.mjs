// #12: a made-up bakery's brain on the Rust server: built from the page, its map, and a search with its hits.
//   notes first, in the app's container: bash scripts/proof/brain-notes.sh ~/bakery
// The bot page needs a team. A server that has no team route yet (501) gets this one from here; all of /api/brain is real.
const cwd = process.env.BRAIN_CWD ?? "/home/purr/bakery";
const team = {
  id: "bakery", name: "River Street bakery", kind: "team", source: { type: "manual", path: "" }, importedAt: "2026-12-30T00:00:00Z", teams: [],
  bots: [{ id: "mali", name: "Mali", title: "Shop desk", soul: "I answer the bakery's customers.", cwd }],
};
const scene = { clip: { x: 120, y: 90, width: 1120, height: 680 } }; // the brain's own window
export default async ({ page, open, shot, api }) => {
  for (const [path, answer] of [["/api/workspaces", [{ ...team, bots: 1 }]], ["/api/workspaces/bakery", team]])
    await page.route((u) => u.pathname === path, async (r) => {
      const real = await r.fetch();
      return real.status() < 400 ? r.fulfill({ response: real }) : r.fulfill({ json: answer });
    });
  await page.addInitScript(() => localStorage.setItem("purrbot-workspace", "bakery"));
  await open("/wbot/mali", 1500);
  await page.getByRole("button", { name: /Build brain|Rebuild|Add \d+ pending/ }).click();
  await page.getByRole("button", { name: "Done" }).waitFor({ timeout: 60_000 });
  await page.waitForTimeout(2500);
  await shot("built", scene);
  await page.getByRole("button", { name: "Done" }).click();
  await page.waitForTimeout(600);
  await shot("card", { clip: { x: 1020, y: 60, width: 340, height: 420 } });
  await page.getByRole("button", { name: "View brain" }).click();
  await page.waitForTimeout(6500);
  // hover a memory near the middle of the map
  const at = await page.evaluate(() => window.__brainPoint?.(0.3, 0.55));
  if (at) await page.mouse.move(at[0], at[1]);
  await page.waitForTimeout(900);
  await shot("graph", scene);
  await page.mouse.move(5, 5);
  const box = page.getByPlaceholder(/Ask the brain/);
  for (const [name, q] of [["search", "how do we roll back a release?"], ["search-thai", "เว็บพังแล้วจะย้อนเวอร์ชันยังไง"], ["search-nothing", "quantum lattice chromodynamics"]]) {
    await box.fill(q);
    await page.keyboard.press("Enter");
    await page.waitForTimeout(1200);
    await shot(name, scene);
    const r = await api("/api/brain/search", { method: "POST", body: { cwd, q, k: 3 } });
    console.log(`${q}\n  ${r.hits.map((h) => `${h.score} ${h.where}`).join("\n  ") || "nothing close enough"}  (${r.ms} ms)`);
  }
};
