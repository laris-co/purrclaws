// #4: a fresh install opens with its team. No click before the first picture: the browser never chose a workspace.
// Then the team page, its YAML, and one room where a thClaws member and an omp member answer the same question.
export default async ({ page, open, shot, idle, api }) => {
  await open("", 1500);
  await shot("home");
  await open("/team", 1500);
  await shot("team");
  await page.getByRole("button", { name: "Team file" }).click();
  await page.getByText("Reading the charter…").waitFor({ state: "detached" }).catch(() => {});
  await page.getByRole("button", { name: "oracles/konja/config.yaml" }).click();
  await page.waitForTimeout(900);
  await shot("yaml");
  await open("/rooms", 1200);
  await page.getByRole("button", { name: "New", exact: true }).click();
  await page.getByPlaceholder("Room name (optional)").fill("Moving day");
  for (const name of ["Siam", "Konja"]) await page.getByRole("button", { name: new RegExp(`^${name}`) }).click();
  await page.getByRole("button", { name: /^Create room/ }).click();
  await page.waitForTimeout(700);
  const box = page.locator("textarea").last();
  // a question that needs no tool: omp would ask before it runs one, and nobody is here to say yes
  await box.fill("We move this app to a new machine tonight. One or two sentences from each of you, from what you know, running nothing: what do you look at first, and what do you never do?");
  await page.keyboard.press("Enter");
  // both have answered when the room holds three messages and nobody is busy
  for (let i = 0; i < 180; i++) {
    const [r] = await api("/api/rooms?workspace=clowder");
    if (r?.count >= 3 && !r.busy) break;
    await page.waitForTimeout(1000);
  }
  await page.waitForTimeout(1500);
  await page.getByText("We move this app").last().scrollIntoViewIfNeeded();
  await shot("room");
};
