// #13: Allow in the page opens the chat's own folder to thClaws' shell, not the rest: the system's sandbox refuses.
// Before it: the folder is there (/home/purr/hello).
export default async ({ page, open, shot, say, idle }) => {
  await open("/new?cwd=/home/purr/hello");
  await say("Use Bash once, with exactly this command, and then say in one sentence what the system answered: echo hello > mine.txt; echo hello > /home/purr/outside.txt; ls");
  const allow = page.getByRole("button", { name: "Allow", exact: true });
  await allow.waitFor({ timeout: 120_000 });
  await allow.click();
  await idle();
  await page.getByRole("button", { name: /Bash/ }).first().click();
  await page.waitForTimeout(700);
  await shot("page");
};
