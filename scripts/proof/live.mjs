// #9: a session set to "Long run" in its chat: it is woken in a herdr pane, shown as live, written to from the page, and its
// question is answered over the API. SESSION is a chat of thClaws or omp in the container (herdr must be installed there).
export default async ({ page, open, shot, say, api }) => {
  const all = await api("/api/sessions?limit=200");
  const id = process.env.SESSION ?? all.find((s) => s.engine === "thclaws" && s.cwd.endsWith("/api")).sessionId;
  const at = `/api/sessions/${id}`;
  const live = async (want, ms = 40_000) => {
    for (const end = Date.now() + ms; Date.now() < end; await page.waitForTimeout(400)) {
      const s = await api(`${at}/status`);
      if (s.kind === "pane" && (!want || s.status === want)) return s;
    }
    throw new Error(`not ${want ?? "live"} in time`);
  };
  await api(`${at}/keep`, { method: "POST", body: { sleep: null } });
  await open(`/s/${id}`, 2000);
  await page.getByRole("button", { name: /^Sleep:/ }).first().click();
  await page.getByText("Long run · 4 h").first().click();
  await live("idle");
  await page.getByText("live, idle").first().waitFor({ timeout: 40_000 });
  await page.getByText(/Long run .* awake/).first().waitFor({ timeout: 40_000 });
  await page.waitForTimeout(800);
  await shot("awake-in-herdr");
  console.log(JSON.stringify(await api(`${at}/keep`)));
  // typed into the pane; there it asks before it runs anything
  await say("Run the shell command: date > now.txt. Then answer with one word.");
  await live("blocked");
  await page.getByText("needs you").first().waitFor({ timeout: 40_000 });
  await page.waitForTimeout(600);
  await shot("needs-you");
  const { ask } = await api(`${at}/ask`);
  console.log(ask.question.join(" | "), "=>", ask.options.map((o) => `${o.n} ${o.label}`).join(", "));
  console.log(JSON.stringify(await api(`${at}/ask`, { method: "POST", body: { choose: 1 } })));
  await live("idle");
};
