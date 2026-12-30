// #11: a chat goes on in the Terminal view, in the engine's own program.
export default async ({ page, open, shot, say, idle, api }) => {
  for (const engine of ["thclaws", "omp"]) {
    await api("/api/config", { method: "PUT", body: { engine } });
    await open("/new?cwd=/home/purr/demo");
    await say("Read README.md here. Who is Purr? One short sentence.");
    await page.waitForFunction(() => /#\/s\//.test(location.hash), null, { timeout: 60_000 });
    await idle();
    await page.getByText("Terminal", { exact: true }).first().click();
    await page.waitForTimeout(6000);
    await page.locator("canvas").first().click();
    await page.keyboard.type("And what did I ask you before this?");
    await page.keyboard.press("Enter");
    await page.waitForTimeout(15_000);
    await shot(`terminal-${engine}`);
    const t = (await api("/api/info")).terminals.find((t) => t.running);
    console.log(engine, JSON.stringify(t));
    // back in the chat: what was said in the terminal is there
    await page.getByText("Chat", { exact: true }).first().click();
    await page.waitForTimeout(4000);
    await page.reload(); // an open page asks GET /api/sessions/:id/writer for this; a server without that route needs a reload
    await page.waitForTimeout(3000);
    await shot(`chat-again-${engine}`);
  }
};
