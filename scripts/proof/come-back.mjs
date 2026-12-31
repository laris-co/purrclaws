// A tab that was open while the server was away reads again by itself. The gap is played in the browser: reads fail, then
// the event stream drops and comes back, as at a restart. Run after mend-page.mjs (it needs a session).
export default async ({ page, open, api }) => {
  const streams = [];
  await page.routeWebSocket(/\/api\/events/, (ws) => (streams.push(ws), ws.connectToServer()));
  await page.goto("about:blank"); // a fresh document, so that its event stream goes through the route above
  await open("/chats", 1500);
  const [first] = await api("/api/sessions");
  await page.route(/\/api\/sessions/, (r) => r.abort());
  await page.evaluate((h) => (location.hash = h), `/s/${first.sessionId}`);
  const broken = page.getByText("Could not load this session", { exact: false });
  await broken.waitFor({ timeout: 10000 });
  console.log("away:", await broken.innerText());
  await page.unroute(/\/api\/sessions/);
  await streams.at(-1).close();
  await broken.waitFor({ state: "detached", timeout: 10000 });
  console.log("back: the session was read again without a reload");
};
