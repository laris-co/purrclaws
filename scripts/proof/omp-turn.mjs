// #8: a chat on omp in the page: one tool call allowed, one denied, then the page is loaded again and the talk goes on.
// Before it: Settings has omp as the engine, and the folder is there.
export default async ({ page, open, shot, say, idle }) => {
  await open("/new?cwd=/home/purr/plants");
  await say("Write water.txt with the word Monday, using your write tool. Then run the command `rm water.txt` with bash. If one of them is refused, say so in one sentence and stop.");
  const allow = page.getByRole("button", { name: "Allow", exact: true });
  await allow.waitFor({ timeout: 120_000 });
  await shot("card");
  await allow.click();
  await page.getByText(/rm water\.txt/).last().waitFor({ timeout: 120_000 });
  const deny = page.getByRole("button", { name: "Deny" });
  await deny.waitFor({ timeout: 120_000 });
  await deny.click();
  await idle();
  await page.reload();
  await page.waitForTimeout(2500);
  await say("Which word is in water.txt? Look with your read tool, then say only the word.");
  await idle();
  await page.waitForTimeout(500);
  await shot("page");
};
