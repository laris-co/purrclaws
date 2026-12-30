// #2: a chat with no engine chosen answers on thClaws; omp is the second one; no Claude Code engine is offered.
export default async ({ page, open, shot, say, idle, api }) => {
  await open("/new?cwd=/home/purr/hello");
  await page.getByLabel("Engine", { exact: true }).first().click();
  await page.waitForTimeout(400);
  await shot("engines");
  await page.keyboard.press("Escape");
  await say("Read README.md here and tell me in one sentence what it says. Which engine are you?");
  await idle();
  await shot("thclaws-chat");
  const names = (await api("/api/engines")).map((e) => `${e.id}${e.default ? " (default)" : ""}`);
  console.log("engines:", names.join(", "));
};
