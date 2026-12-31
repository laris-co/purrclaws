// "Run in herdr" on a thClaws chat of a new install: herdr is not running yet, the unnamed session starts when picked, and
// the Terminal view shows the chat's own program in the pane. One short model call.
export default async ({ page, open, shot, say, idle, api }) => {
  await open("/new?cwd=/home/purr/hello");
  await say("Answer with the one word: ready");
  await idle();
  const chat = page.url();
  await page.getByRole("button", { name: "Run in herdr" }).first().click();
  const pick = page.getByRole("button", { name: /default/ });
  await pick.waitFor();
  await page.waitForTimeout(1500);
  const clip = await page.getByText("fork of", { exact: false }).locator("xpath=../..").boundingBox();
  await shot("picker", { clip });
  await pick.click();
  await page.getByText("Running as", { exact: false }).waitFor({ timeout: 60000 });
  console.log(await page.getByText("Running as", { exact: false }).innerText());
  await page.keyboard.press("Escape");
  // the copy that runs in the pane is the newest session
  const fork = (await api("/api/sessions")).find((s) => (s.title ?? s.summary ?? "").includes("(herdr)"));
  console.log("fork:", fork?.sessionId);
  await page.waitForTimeout(6000);
  await open(`/s/${fork.sessionId}`, 2500);
  await page.getByText("Terminal", { exact: true }).first().click();
  await page.waitForTimeout(8000);
  await shot("terminal");
};
