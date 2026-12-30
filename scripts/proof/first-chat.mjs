// #59: the first chat of a new person is in the History, however it was started: New chat (the lead answers), a member's own
// folder by its path alone, and nobody. The server needs a team from a charter and no chats. One short turn each. With
// PURRCLAWS_FAKE_ENGINE=1 on the server and ENGINE=fake, nobody's chat is scripted; a member answers on its own engine (a
// member's engine goes before a folder's), so the first two still ask the model.
export default async ({ page, open, shot, idle, api }) => {
  const [, team] = await api("/api/workspaces");
  const ws = await api(`/api/workspaces/${team.id}`);
  const lead = ws.bots.find((b) => b.chief), other = ws.bots.find((b) => !b.chief);
  // the home folder too: nobody's chat runs there, and without this a real model answers it
  const home = (await api("/api/info")).home;
  if (process.env.ENGINE) await api("/api/prefs", { method: "PUT", body: { ...(await api("/api/prefs")), engine: Object.fromEntries([lead.cwd, other.cwd, home].map((f) => [f, process.env.ENGINE])) } });
  const phone = page.viewportSize().width < 640;
  const listed = async (text) => {
    if (phone) await open("/chats", 1500);
    const row = page.locator(phone ? "main a" : "aside.site-sidebar a").filter({ hasText: text });
    await row.first().waitFor({ timeout: 5000 });
    const s = (await api("/api/sessions?limit=50")).find((x) => x.firstPrompt.startsWith(text));
    console.log(`✓ "${text}" is in the History, tag ${s.tag ?? "none"}, folder ${s.cwd}`);
    // "Yours" in another browser goes by this, not by what this one has opened
    if (s.origin !== "human") throw new Error(`"${text}" is recorded as ${s.origin}, not as a person's`);
    return s;
  };
  const chat = async (hash, text) => {
    await open(hash, 1500);
    if (hash === "/new") await shot("new-chat");
    const box = page.locator("textarea").last();
    await box.fill(`${text}. Answer with one word.`);
    await page.keyboard.press("Enter");
    await idle();
    return listed(text);
  };
  const is = (ok, what) => {
    if (!ok) throw new Error(what);
  };
  is((await chat("/new", "Good morning")).tag?.endsWith(`:${lead.id}`), "New chat was not with the lead");
  is((await chat(`/new?cwd=${encodeURIComponent(other.cwd)}`, "What is your job")).tag?.endsWith(`:${other.id}`), "a member's folder did not carry its tag");
  is(!(await chat("/new?bot=", "Is it Monday")).tag, "nobody's chat has a tag");
  if (phone) await open("/chats", 1200);
  await shot("history");
};
