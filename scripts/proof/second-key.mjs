// #50 and #62: a turn on a second GLM key from a real `pass` store, and why a chat does not answer, in words. The store in the
// container holds a made-up key under glm/second-account (pass init, pass insert), so Z.ai refuses it: that is how one sees
// which key the turn ran on. Then the same chat goes on with the server's own key.
export default async ({ page, open, shot, say, idle, api }) => {
  // LANGUAGE=th: the same in Thai, up to the panel
  const th = process.env.LANGUAGE === "th";
  if (th) await page.addInitScript(() => localStorage.setItem("purrbot-lang", "th"));
  const refused = th ? /key ถูกปฏิเสธ/ : /The key was refused/;
  const [, team] = await api("/api/workspaces");
  const lead = (await api(`/api/workspaces/${team.id}`)).bots.find((b) => b.chief);
  if (!th && !((await api("/api/config")).providers ?? []).length) {
    await open("/settings?s=engines", 1200);
    await page.getByRole("button", { name: "Add a key" }).click();
    await page.getByPlaceholder(/name/i).last().fill("Second account");
    await page.getByPlaceholder(/pass|glm\//i).last().fill("glm/second-account");
    await page.getByRole("button", { name: "Save settings" }).click();
    await page.waitForTimeout(900);
    await shot("the-key-in-settings");
  }
  console.log(JSON.stringify((await api("/api/config")).providers));
  await open("/new", 1500);
  await page.getByRole("button", { name: /^(Environment|สภาพแวดล้อม)/ }).last().click();
  await page.getByRole("option", { name: /Second account/ }).click();
  await page.waitForTimeout(500);
  await say("What do we need for Monday? One word.");
  await idle();
  const [s] = await api("/api/sessions?limit=1");
  const proof = (await api("/api/proof")).find((p) => p.session === s.sessionId);
  console.log("the turn ran on:", JSON.stringify(proof?.creds ?? proof));
  const h = await api(`/api/sessions/${s.sessionId}/health`);
  console.log(h.checks.map((c) => `${c.level} ${c.key}: ${c.text}`).join("\n"));
  await page.getByRole("button", { name: refused }).waitFor();
  await page.getByRole("button", { name: refused }).click();
  await page.waitForTimeout(400);
  await shot("why-not");
  if (th) return;
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: /^Environment/ }).last().click();
  await page.getByRole("option", { name: /Server/ }).first().click();
  await page.waitForTimeout(500);
  await say("And now? One word.");
  await idle();
  await page.waitForTimeout(1500);
  const again = await api(`/api/sessions/${s.sessionId}/health`);
  console.log("with the server's key:", again.level, "·", (await page.locator(".md").last().innerText()).slice(0, 80));
  await shot("answers-again");
};
