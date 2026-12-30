// #11: a chat goes on in the Terminal view, in the engine's own program.
export default async ({ page, open, shot, say, idle, api }) => {
  for (const engine of ["thclaws", "omp"]) {
    await api("/api/config", { method: "PUT", body: { engine } });
    await open("/new?cwd=/home/purr/demo");
    await say("Read README.md here. Who is Purr? One short sentence.");
    await page.waitForFunction(() => /#\/s\//.test(location.hash), null, { timeout: 60_000 });
    await idle();
    await page.getByRole("button", { name: "Terminal" }).or(page.getByRole("radio", { name: "Terminal" })).or(page.getByRole("tab", { name: "Terminal" })).first().click();
    await page.waitForTimeout(6000);
    await page.locator("canvas").first().click();
    await page.keyboard.type("And what did I ask you before this?");
    await page.keyboard.press("Enter");
    await page.waitForTimeout(15_000);
    await shot(`terminal-${engine}`);
    const t = (await api("/api/info")).terminals.find((t) => t.running);
    console.log(engine, JSON.stringify(t));
  }
};
