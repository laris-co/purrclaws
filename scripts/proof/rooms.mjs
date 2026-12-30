// #10, #24: a room where two bots answer, the task board, and Your data, on the Rust server with real turns. The team
// "cafe" (Mali, Krit) has to be there: scripts/proof/rooms-seed.sh makes it.
//   up sh "$(cat scripts/proof/rooms-seed.sh)" && up shot scripts/proof/rooms.mjs <out dir>
export default async ({ page, open, shot, api }) => {
  const post = (path, body) => api(path, { method: "POST", body });
  const wait = async (path, so, ms = 150_000) => {
    for (const end = Date.now() + ms; Date.now() < end; await page.waitForTimeout(700)) {
      // a bot may ask for something first: a command is refused (in a room it has @names), a file in its folder is fine
      for (const c of await api("/api/approvals")) {
        const run = /^bash$/i.test(c.tool);
        await post(`/api/approvals/${c.id}`, run ? { allow: false, reason: "No commands here: ask him in this room, write @Krit in your answer." } : { allow: true });
      }
      const v = await api(path);
      if (so(v)) return v;
    }
    throw new Error(`${path} never got there`);
  };
  await page.addInitScript(() => localStorage.setItem("purrbot-workspace", "cafe"));

  const room = await post("/api/rooms", { workspace: "cafe", members: ["mali", "krit"], name: "New prices" });
  await open(`/rooms/${room.id}`);
  const box = page.locator("textarea").last();
  await box.fill("@Mali read menu.md: what do we sell, and for how much? Then ask Krit which one loses money (he has costs.md). One line each, please.");
  await page.keyboard.press("Enter");
  const r = await wait(`/api/rooms/${room.id}`, (v) => !v.busy && v.messages.length >= 3);
  console.log("in the room:", r.messages.map((m) => `${m.name}: ${m.text.slice(0, 300)}`).join("\n  "));
  // the page hears of the answers by itself: no reload
  await page.locator("[data-engine]").nth(1).waitFor({ timeout: 10_000 });
  await page.waitForTimeout(500);
  await shot("room");

  const task = (bot, title, detail, more = {}) => post("/api/tasks", { workspace: "cafe", bot, title, detail, ...more });
  const sum = await task("krit", "Add up what one of each costs us", "From costs.md. One line, no more.", { run: true, by: "Mali" });
  await wait(`/api/tasks/${sum.id}`, (t) => t.status !== "doing");
  await task("mali", "Write a sign for the new cake price", "Two lines, friendly.");
  await post("/api/tasks", { workspace: "cafe", bot: "mali", title: "Give the menu three better names", detail: "Keep the prices. Write names.md.", run: true });
  await open("/tasks", 900);
  await page.getByText("Add up what one of each costs us").click();
  await page.waitForTimeout(400);
  await shot("tasks");
  await open("/data", 1500);
  await shot("data");
};
