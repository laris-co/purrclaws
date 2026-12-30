// #10: a room where two bots answer, the task board, and Your data, on the Rust server. The team "cafe" (Mali, Krit) is
// there already. A route the server under test does not have yet (501) is answered by the Bun server beside it, on 4848.
export default async ({ page, open, shot, api, base }) => {
  await page.route("**/api/**", async (route) => {
    const q = route.request();
    if (q.url().includes("/api/events") || /api\/(rooms|tasks|data)/.test(q.url())) return route.continue(); // always the server under test
    const r = await route.fetch();
    if (r.status() !== 501) return route.fulfill({ response: r });
    console.log(`from the Bun server: ${new URL(q.url()).pathname}`);
    return route.fulfill({ response: await route.fetch({ url: q.url().replace(base, "http://127.0.0.1:4848") }) });
  });
  const post = (path, body) => api(path, { method: "POST", body });
  const wait = async (path, so, ms = 150_000) => {
    for (const end = Date.now() + ms; Date.now() < end; await page.waitForTimeout(700)) {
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
  await page.reload(); // the same address: open() alone would not load it again
  await page.waitForTimeout(1500);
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
