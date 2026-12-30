// The hub on the Rust server: ⌘J shows a bot's worktrees, a line goes to one of them, and a sync brings their reports to main.
// scripts/proof/hub-seed.sh makes the data first.
export default async ({ page, open, shot, api, idle }) => {
  await page.addInitScript(() => localStorage.setItem("purrbot-workspace", "demo"));
  const tree = await api("/api/orchestra/tree?ws=demo&bot=shop");
  console.log(tree.report);
  await open("/", 1500);
  await page.keyboard.press("Control+j");
  await page.getByText("price-list", { exact: true }).last().click();
  await page.keyboard.type("Cake is 60. Add it and tell me when it is in. Use no tools now, just say ok.");
  await page.waitForTimeout(400);
  await shot("send-bar");
  await page.keyboard.press("Enter");
  await page.getByText("answering in a one-shot turn").waitFor({ timeout: 20_000 });
  await shot("sent");
  // until that turn is over: its session is busy, and a sync would only say so
  const busy = async () => (await api("/api/working")).length > 0;
  for (let i = 0; i < 90 && (await busy()); i++) await page.waitForTimeout(1000);

  let s = await api("/api/orchestra/sync", { method: "POST", body: { ws: "demo", bot: "shop", minutes: 3 } });
  for (let i = 0; i < 200 && !s.delivered; i++) {
    await page.waitForTimeout(1000);
    s = await api(`/api/orchestra/sync/${s.id}`);
  }
  console.log(JSON.stringify(s, null, 1));
  for (let i = 0; i < 120 && (await busy()); i++) await page.waitForTimeout(1000);
  await open(`/s/${s.main}`, 2500);
  await shot("report-in-main");
};
