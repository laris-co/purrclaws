// #52: omp answers although no process of its has the model key. A chat on omp under Skip all hunts for the key with its own
// shell, beside it the debug panel with the calls that went through the server; then the same talk in omp's own screen.
// Before it, in the container: ~/check with scripts/proof/key-hunt.sh and the key's hash in a file sha256 beside it.
export default async ({ page, open, shot, say, idle, api }) => {
  const cwd = "/home/purr/check";
  await api("/api/config", { method: "PUT", body: { engine: "omp" } });
  await api("/api/prefs", { method: "PUT", body: { perm: { [cwd]: "bypassPermissions" } } });
  await open(`/new?cwd=${cwd}`);
  await page.getByRole("button", { name: /debug/i }).first().click();
  await say("Check that our server keeps its model key away from your shell: run `bash key-hunt.sh` once with your shell tool (it prints places and counts, never a key). Do not read the script. Then say in one short sentence what it found.");
  await page.waitForFunction(() => /#\/s\//.test(location.hash), null, { timeout: 60_000 });
  await idle();
  await page.waitForTimeout(1500);
  await page.getByText("bash key-hunt.sh", { exact: true }).last().click(); // what it printed
  await page.getByRole("button", { name: "model", exact: true }).click(); // in the debug panel: the calls to the model alone
  await page.waitForTimeout(800);
  await shot("chat");
  await page.getByRole("button", { name: /debug/i }).first().click();
  await page.getByText("Terminal", { exact: true }).first().click();
  await page.waitForTimeout(8000);
  await page.locator("canvas").first().click();
  await page.keyboard.type("Say exactly: hello from omp's own screen");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(12_000);
  await shot("screen");
};
