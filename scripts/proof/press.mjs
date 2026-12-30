// Presses what a person presses most, and fails on the first thing that goes wrong: an error in the page, a request that was
// refused, a menu that does not open, a page that is not the one asked for.
//   scripts/proof/run.sh <container> scripts/proof/press.mjs <out>        (LOOK, SIZE=390x844, LANGUAGE is English only)
// The server needs a team with a lead and some sessions: scripts/proof/fill.ts. It asks no model.
const PHONE = Number((process.env.SIZE || "1360x860").split("x")[0]) < 640;

export default async ({ page, open, shot, api }) => {
  const wrong = [];
  let step = "";
  page.on("pageerror", (e) => wrong.push(`${step}: ${e.message}`));
  page.on("console", (m) => m.type() === "error" && !/Failed to load resource/.test(m.text()) && wrong.push(`${step}: console: ${m.text().slice(0, 200)}`));
  page.on("response", (r) => r.status() >= 400 && wrong.push(`${step}: ${r.status()} ${r.request().method()} ${new URL(r.url()).pathname}`));
  page.on("dialog", (d) => (wrong.push(`${step}: ${d.type()}: ${d.message().slice(0, 200)}`), d.dismiss()));
  const say = (ok, what) => {
    console.log(`${ok ? "✓" : "✗"} ${step}${what ? `: ${what}` : ""}`);
    if (!ok) wrong.push(`${step}: ${what ?? "no"}`);
  };
  const at = async (name, does, is) => {
    step = name;
    try {
      await does();
      await page.waitForTimeout(450);
      const v = is ? await is() : true;
      say(Boolean(v), typeof v === "string" ? v : v ? "" : "not what was asked for");
    } catch (e) {
      say(false, e.message.split("\n")[0]);
      await shot(`wrong-${name.replace(/\W+/g, "-")}`);
      await page.keyboard.press("Escape");
    }
  };
  page.setDefaultTimeout(6000);
  const hash = () => page.evaluate(() => location.hash);
  const on = (h) => async () => (await hash()).startsWith(h) && h;
  const sees = (text, role = "heading") => async () => (await page.getByRole(role, { name: text }).first().isVisible()) && String(text);
  const btn = (name, scope = page) => scope.getByRole("button", { name }).first();

  const [, team] = await api("/api/workspaces");
  const ws = await api(`/api/workspaces/${team.id}`);
  const lead = ws.bots.find((b) => b.chief);
  const other = ws.bots.find((b) => !b.chief);

  // a browser that never was here
  await at(PHONE ? "the first page is Today" : "the first page is the team", () => open("", 1200), async () => (await page.getByText(PHONE ? "Your chats" : ws.name).first().isVisible()));

  // ── the sidebar, or the phone's tab bar
  const side = page.locator("aside.site-sidebar");
  if (PHONE) {
    for (const [name, h] of [["Chats", "#/chats"], ["Live", "#/herdr"], ["Bots", "#/bots"], ["Today", "#/"]]) await at(`tab ${name}`, () => page.getByRole("navigation", { name: "Sections" }).getByRole("link", { name }).click(), on(h));
    await at("More opens the sidebar", () => btn(/^More/).click(), () => side.isVisible());
    await at("Workspaces from there", () => btn("Workspaces", side).click(), on("#/workspaces"));
  } else {
    for (const [name, h] of [["New chat", "#/new"], ["Chats", "#/"], ["Live", "#/herdr"], ["Bots", "#/bots"], ["Workspaces", "#/workspaces"]]) await at(`sidebar ${name}`, () => btn(name, side).click(), on(h));
    await at("sidebar Settings", () => side.getByRole("link", { name: "Settings" }).click(), on("#/settings"));
    await at("History shows all, and yours again", async () => { await btn(/show all/, side).click(); await btn(/show yours/, side).click(); });
    await at("the sidebar hides and comes back", async () => { await btn("Hide sidebar").click(); await btn("Show sidebar").click(); }, () => side.isVisible());
    await at("another workspace", async () => { await side.locator("button[aria-expanded]").first().click(); await side.getByRole("button", { name: /This computer/ }).click(); }, on("#/"));
    await at("and the team again", async () => { await side.locator("button[aria-expanded]").first().click(); await btn(new RegExp(ws.name), side.locator(".absolute")).click(); }, async () => (await page.getByRole("heading", { name: ws.name }).first().isVisible()));
  }

  // ── search
  if (!PHONE) {
    const box = page.getByPlaceholder(/^Go to a page, bot, session/);
    await at("⌘K opens the search", () => page.keyboard.press("Meta+k"), () => box.isVisible());
    await at("a page by name", async () => { await box.fill("proof"); await page.keyboard.press("Enter"); }, on("#/proof"));
    await at("a bot by name", async () => { await page.keyboard.press("Control+k"); await box.fill(lead.name); await page.getByRole("button", { name: new RegExp(`^${lead.name}`) }).first().click(); }, on("#/wbot/"));
    await at("nothing found says so", async () => { await page.keyboard.press("Meta+k"); await box.fill("zzqq"); }, async () => (await page.getByText("Nothing matches “zzqq”.").isVisible()));
    await at("Esc closes it", () => page.keyboard.press("Escape"), async () => !(await box.isVisible()));
    await at("⌘J opens the send bar", () => page.keyboard.press("Meta+j"));
    await at("and Esc closes it", () => page.keyboard.press("Escape"));
  }

  // ── the tabs over the pages
  for (const [first, tabs] of [["#/herdr", ["Board", "Office", "Team"]], ["#/workspaces", ["Workspaces", "Rooms", "Tasks"]], ["#/settings", ["Settings", "Your data", "Plugins", "Proof", "Pair a phone"]], ...(PHONE ? [] : [["#/chats", ["Sessions", "Chats"]]])])
    for (const name of [...tabs, tabs[0]])
      await at(`tab ${name}`, async () => { if (name === tabs[0]) await open(first.slice(1), 500); await page.getByRole("navigation", { name: /^Views of/ }).getByRole("link", { name, exact: true }).click(); }, async () => (await page.getByRole("navigation", { name: /^Views of/ }).getByRole("link", { name, exact: true }).getAttribute("aria-current")) === "page");

  // ── the theme
  const theme = () => page.evaluate(() => document.documentElement.dataset.theme);
  const themeButton = page.getByRole("button", { name: /^Theme:/ });
  await at("dark", async () => { await themeButton.click(); await btn("Dark", page.getByRole("menu")).click(); }, async () => (await theme()) === "dark");
  await at("light", () => btn("Light", page.getByRole("menu")).click(), async () => (await theme()) === "light");
  await at("another look", async () => { const now = await page.evaluate(() => localStorage.getItem("purrbot-look")); await page.getByRole("menuitemradio", { name: now === "purple" ? "Flame" : "Purple" }).click(); await page.waitForLoadState("load"); await page.waitForTimeout(900); }, async () => (await page.locator("[data-look-button]").first().getAttribute("data-look-button")));
  await at("the look from before", async () => { await open("/new", 1200); }, async () => (await page.locator("[data-look-button]").first().getAttribute("data-look-button")));

  // ── New chat: with whom, and the composer's pickers
  await at("New chat starts with the lead", () => open("/new", 1000), async () => (await page.getByText(lead.name, { exact: true }).last().isVisible()) && lead.name);
  await shot("new-chat");
  await at("Change lists the team, and nobody", () => btn(/^Change$/).click(), async () => (await btn(/^Nobody/).isVisible()) && (await btn(new RegExp(`^${other.name}`)).isVisible()));
  await shot("who-answers");
  await at("nobody", () => btn(/^Nobody/).click(), async () => (await hash()) === "#/new?bot=" && (await page.getByText("Nobody", { exact: true }).isVisible()));
  const picker = (label) => page.getByRole("button", { name: new RegExp(`^${label}`) }).last();
  await at("the engine picker", () => picker("Engine").click(), async () => (await page.getByRole("option", { name: /omp/ }).first().isVisible()));
  await at("closes with Esc", () => page.keyboard.press("Escape"));
  await at("a member", async () => { await btn(/^Change$/).click(); await btn(new RegExp(`^${other.name}`)).click(); }, async () => (await hash()).includes(`bot=${other.id}`) && other.name);
  await at("the permissions picker", () => picker("Permissions").click(), async () => (await page.getByRole("option", { name: /Accept edits/ }).isVisible()));
  await at("Accept edits, kept for this folder", () => page.getByRole("option", { name: /Accept edits/ }).click(), async () => (await api("/api/prefs")).perm?.[other.cwd] === "acceptEdits");
  await at("and Ask me again", async () => { await picker("Permissions").click(); await page.getByRole("option", { name: /Ask me/ }).click(); }, async () => (await api("/api/prefs")).perm?.[other.cwd] === "default");
  await at("the model picker", () => picker("Model").click(), async () => `${await page.getByRole("option").count()} choices`);
  await page.keyboard.press("Escape");
  if (await page.getByRole("button", { name: /^Environment/ }).count()) await at("the environment picker", async () => { await picker("Environment").click(); await page.keyboard.press("Escape"); });

  // ── a bot: its card, its menu, its settings
  await at("the bots", () => open("/bots", 900));
  const card = page.locator(`a[href="#/wbot/${lead.id}"]`).first();
  if (!PHONE) {
    for (const [name, h] of [["Open", "#/wbot/"], ["New chat", "#/new?cwd="], ["Bot settings", `#/wbot/${lead.id}?settings=1`]])
      await at(`the bot's menu: ${name}`, async () => { await open("/bots", 700); await card.click({ button: "right" }); await page.getByRole("menuitem", { name, exact: true }).click(); }, on(h));
  } else await at("a bot, and its settings", async () => { await card.click(); await btn("Bot settings").click(); }, async () => { const b = await page.getByText("Also called").boundingBox(); return b && b.y > 0 && b.y < 800; });
  await at("a change of its title is saved", async () => {
    const f = page.getByLabel("Title", { exact: true });
    await f.fill("Keeps everyone honest");
    await btn("Save").click();
    await page.waitForTimeout(600);
  }, async () => (await api(`/api/workspaces/${ws.id}`)).bots.find((b) => b.id === lead.id).title === "Keeps everyone honest");
  await api(`/api/workspaces/${ws.id}/bots/${lead.id}`, { method: "PUT", body: { title: lead.title } });

  // ── a chat: its menu, its state, the bell and the debug panel
  // one that a turn was run on: a talk that only its engine keeps (begun in a terminal) has no state line to open
  const all = await api("/api/sessions?limit=200");
  let s = all[0];
  for (const x of all.filter((x) => x.tag?.includes(lead.id)))
    if ((await api(`/api/sessions/${x.sessionId}/status`)).engine) {
      s = x;
      break;
    }
  await at("a chat opens", () => open(`/s/${s.sessionId}`, 1200), async () => (await page.locator("textarea").last().isVisible()));
  await at("its state under the box opens", () => page.getByRole("button", { name: /→|live, idle|GLM/ }).last().click(), async () => (await page.getByText(/Nothing stands in its way|Why does it not answer/).isVisible()));
  await shot("chat-state");
  await page.keyboard.press("Escape");
  await at("Fork is there", () => {}, async () => (await btn("Fork").isVisible()));
  if (!PHONE) {
    await at("its menu in the History", () => side.locator(`a[href="#/s/${s.sessionId}"]`).click({ button: "right" }), async () => `${await page.getByRole("menuitem").count()} lines`);
    await at("pin, and unpin", async () => {
      await page.getByRole("menuitem", { name: "Pin", exact: true }).click();
      await page.waitForTimeout(400);
      if (!(await api("/api/prefs")).pinnedSessions.includes(s.sessionId)) throw new Error("not pinned");
      await side.locator(`a[href="#/s/${s.sessionId}"]`).click({ button: "right" });
      await page.getByRole("menuitem", { name: "Unpin" }).click();
    });
    await at("the debug panel", () => btn(/^Debug/).click());
    await at("closes again", () => btn(/^Debug/).click());
  }
  await at("the bell", () => btn(/^Notifications/).click(), () => page.getByText("Notifications", { exact: true }).isVisible());
  await page.keyboard.press("Escape");

  // ── Settings: Save
  const idle = page.getByRole("spinbutton").first();
  await at("Settings", () => open("/settings?s=engines", 1000), async () => (await btn("Save settings").isDisabled()) && "nothing to save yet");
  const before = await idle.inputValue();
  await at("Save writes it down", async () => { await idle.fill("45"); await btn("Save settings").click(); await page.waitForTimeout(500); }, async () => JSON.stringify(await api("/api/config")).includes("45"));
  await at("and it is there after a reload", async () => { await page.reload(); await page.waitForTimeout(1000); }, async () => (await idle.inputValue()) === "45");
  await at("back to what it was", async () => { await idle.fill(before); await btn("Save settings").click(); });
  await at("Test now asks the engines", () => btn("Test now").click());
  for (const name of ["Plugins", "People", "Account", "Import defaults", "This browser", "Where things are kept", "Hidden sessions"]) await at(`Settings: ${name}`, () => page.getByRole("main").getByRole("button", { name, exact: true }).or(page.getByRole("main").getByRole("link", { name, exact: true })).last().click());

  if (wrong.length) throw new Error(`${wrong.length} went wrong:\n  ${[...new Set(wrong)].join("\n  ")}`);
  console.log("everything pressed, nothing wrong");
};
