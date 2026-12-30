// #10: a fresh install on the Rust server opens with the team of the charter that ships. Then: a member is added on the
// page (a commit on a branch of the charter), the YAML it is made of, and an engine nobody has, refused in words.
export default async ({ page, open, shot, api }) => {
  await open("/team", 1800);
  await shot("team");
  await page.getByRole("button", { name: "Add a member" }).click();
  await page.getByPlaceholder("small letters, like mee").fill("mee");
  await page.getByPlaceholder("answers the shop chat").fill("Answers the phone");
  await page.locator("select").last().selectOption({ label: "omp" }).catch(() => {});
  await page.locator("textarea").last().fill("You are Mee, who answers the phone.\n\nYou are short and kind, and you never promise what nobody checked.");
  await page.waitForTimeout(300);
  await shot("add-member-form");
  await page.getByRole("button", { name: "Commit to charter" }).click();
  await page.getByText("added to the charter").waitFor();
  await page.waitForTimeout(1500);
  await page.getByText("added to the charter").scrollIntoViewIfNeeded();
  await shot("member-added");
  await page.getByRole("button", { name: "Team file" }).click();
  await page.getByRole("button", { name: "oracles/siam/config.yaml" }).click();
  await page.waitForTimeout(900);
  await shot("yaml");
  const ws = await api("/api/workspaces/clowder");
  console.log(ws.bots.map((b) => `${b.name} on ${b.engine}`).join(", "));
  const no = await api("/api/workspaces/clowder/charter/members", { method: "POST", body: { name: "zed", engine: "gpt" } });
  console.log("an engine nobody has:", no.error);
};
