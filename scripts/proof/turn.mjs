// #7: a chat turn with a tool call, its result and an open Allow / Deny card; then the same chat after Deny.
export default async ({ page, open, shot, say, idle }) => {
  await open("/new?cwd=/home/purr/hello");
  await say(process.env.SAY ?? "Read README.md, then write a file cats.txt with three cat names, one per line. Use your tools.");
  await page.getByRole("button", { name: "Deny" }).waitFor({ timeout: 120_000 });
  // open what the first tool gave back
  await page.getByRole("button", { name: /Read.*README/ }).first().click();
  await page.waitForTimeout(600);
  await shot("card");
  await page.getByRole("button", { name: "Deny" }).click();
  await idle();
  await shot("denied");
};
