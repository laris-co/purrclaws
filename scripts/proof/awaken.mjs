// A bot is made on the page and awakens: its scene, its first question, and its own page at the end. A handful of model calls.
export default async ({ page, open, shot, api }) => {
  await open("/newbot", 1200);
  const name = `Mee ${Date.now() % 1000}`;
  await page.locator("input").first().fill(name);
  await page.locator("input").nth(1).fill(`mee-${Date.now() % 1000}`);
  await page.getByLabel(/^Title/).fill("Answers the phone").catch(() => {});
  await page.getByRole("button", { name: /Awaken/ }).last().click();
  await page.waitForTimeout(9000);
  await shot("awakening");
  // which language, then what the bot itself wants to know: it may decide both
  for (const n of [1, 2]) {
    await page.locator("button:enabled", { hasText: "Decide yourself" }).waitFor({ timeout: 150_000 });
    await page.waitForTimeout(800);
    await shot(`asks-${n}`);
    await page.getByRole("button", { name: "Decide yourself" }).click();
    await page.waitForTimeout(2000);
  }
  await page.getByText(/to meet/).waitFor({ timeout: 240_000 });
  await shot("ready");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(2500);
  await shot("its-page");
  const [, team] = await api("/api/workspaces");
  console.log((await api(`/api/workspaces/${team.id}`)).bots.map((b) => `${b.name}: ${(b.soul ?? "").length} letters of soul`).join(", "));
};
