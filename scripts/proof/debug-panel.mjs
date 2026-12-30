// #12: the debug panel on the Rust server while a chat runs: what happens behind the page as it happens, and the calls
// under each request with their time.
export default async ({ page, open, shot, say, api }) => {
  await api("/api/config", { method: "PUT", body: { engine: "fake" } });
  await open("/new?cwd=/home/purr/hello&debug=1");
  await page.getByRole("button", { name: /debug/i }).first().click();
  await page.waitForTimeout(500);
  await say("slow please");
  await page.waitForSelector('[aria-label="Stop the turn"]', { timeout: 15_000 });
  await page.waitForTimeout(1500);
  await shot("events-while-a-chat-runs");
  await page.getByRole("button", { name: "Calls", exact: true }).click();
  await page.waitForTimeout(400);
  await shot("calls");
  await page.click('[aria-label="Stop the turn"]');
};
