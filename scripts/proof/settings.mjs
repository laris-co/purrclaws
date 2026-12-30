// Issue #6, settings and system routes on the Rust server. The home was made by the lines in the pull request: a ghq folder
// with two repositories and a worktree, one .envrc that brings a GLM key of its own (made up), one provider on Z.ai.
export default async ({ page, open, shot, api, base }) => {
  const main = { clip: { x: 260, y: 0, width: 1100, height: 860 } }; // without the sidebar: its lists are other parts
  const repo = "/home/purr/Code/github.com/demo/kitchen";
  const engines = await api("/api/engines");
  for (const e of engines) console.log(e.id, "|", e.status, "| models:", (await api(`/api/engines/${e.id}/models`)).length);
  console.log("auth:", JSON.stringify(await api(`/api/auth?cwd=${repo}`)));
  console.log("where:", JSON.stringify(await api(`/api/where?cwd=${repo}&cwd=/home/purr/Code/github.com/demo/kitchen-fix`)));

  await open(`/new?cwd=${repo}`, 1500);
  await page.getByLabel("Credentials", { exact: true }).first().click();
  await page.waitForTimeout(500);
  await shot("credentials", main);
  await page.keyboard.press("Escape");


  await page.getByRole("button", { name: "Change", exact: true }).first().click();
  await page.getByPlaceholder(/^Search 3 repos/).fill("demo");
  await page.waitForTimeout(700);
  await shot("repositories", main);

  await page.goto(`${base}/openapi`, { waitUntil: "load" });
  await page.getByText("purrclaws API").first().waitFor({ timeout: 30_000 });
  await page.waitForTimeout(1500);
  await shot("api-document");
  await page.goto(`${base}/openapi#tag/config/POST/api/reset`, { waitUntil: "load" });
  await page.reload({ waitUntil: "load" });
  await page.getByText("Start over").first().waitFor({ timeout: 30_000 });
  await page.waitForTimeout(3000);
  await shot("api-route");
};
