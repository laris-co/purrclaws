// #12: the debug panel on the Rust server while a chat runs: what happens behind the page as it happens, and the calls
// under each request with their time (an MCP client's tool and the routes it asked).
//   PURRCLAWS_FAKE_ENGINE=1 on the server, a team "demo-team" with a bot (scripts/proof/mcp-client.ts makes one)
export default async ({ page, open, shot, say, api, base }) => {
  await api("/api/config", { method: "PUT", body: { engine: "fake" } });
  await open("/new?cwd=/home/purr/bots/alpha");
  await page.getByRole("button", { name: /debug/i }).first().click();
  await page.waitForTimeout(500);
  await say("slow please");
  await page.waitForSelector('[aria-label="Stop the turn"]', { timeout: 15_000 });
  await page.waitForTimeout(1500);
  await shot("events-while-a-chat-runs");
  const { token } = await api("/api/pair", { method: "POST", body: {} });
  const tool = (name, args = {}) =>
    page.request.post(`${base}/mcp`, {
      headers: { authorization: `Bearer ${token}`, accept: "application/json, text/event-stream", "content-type": "application/json" },
      data: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
    });
  await tool("list_bots");
  await tool("read_chat", { session_id: "11111111-2222-3333-4444-555555555555" });
  await tool("send_message", { text: "hello", workspace: "demo-team", bot: "alpha" });
  await page.getByRole("button", { name: "Calls", exact: true }).click();
  await page.getByText("Hide calls under 1 ms").click();
  await page.waitForTimeout(400);
  await shot("calls", { clip: { x: 960, y: 0, width: 400, height: 560 } });
  await page.click('[aria-label="Stop the turn"]');
};
