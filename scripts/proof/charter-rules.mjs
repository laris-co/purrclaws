// #46: the charter was changed on disk (another name for the team, Korat on another engine, two members with Thai names)
// and the page reads it again: the same team, and what changed in words. Then Siam answers as itself, in its own folder
// inside a home that is a git repository, and a mistake in the YAML says where it is. charter-rules.sh changes the files.
export default async ({ page, open, shot, say, idle, api }) => {
  await open("/team", 1500);
  if ((await api("/api/workspaces/clowder/charter")).check?.length) {
    await page.waitForTimeout(500);
    return await shot("mistake");
  }
  await page.getByRole("button", { name: "Read it again" }).click();
  await page.getByText("the team is called").waitFor();
  await page.waitForTimeout(1200);
  await shot("read-again");
  const ws = await api("/api/workspaces/clowder");
  console.log(ws.id, ws.name, ws.bots.map((b) => `${b.id}=${b.name} on ${b.engine ?? "the default"}`).join(", "));
  await page.getByRole("button", { name: "Chat", exact: true }).first().click();
  await page.waitForTimeout(1200);
  await say("Who are you, who else is in your team, and in which folder are you? Three short sentences, no tools.");
  await idle();
  await shot("answers-as-itself");
};
