// The pictures of README.md and README.th.md, from a fresh install with the team that comes with it (real thClaws and omp).
// Three acts, so that a second try need not begin again: ONLY=team,chat,th scripts/proof/run.sh … (none: all of them).
const wanted = (process.env.ONLY ?? "team,chat,th").split(",");

export default async ({ page, open, shot, say, idle, api }) => {
  const member = async (name) => (await api("/api/workspaces/clowder")).bots.find((b) => b.name.startsWith(name));

  if (wanted.includes("team")) {
    await open("/team", 1500);
    await shot("team");
  }

  // the first step of the README: a member, a wish, a card to answer
  if (wanted.includes("chat")) {
    await open("/team", 1200);
    await page.getByRole("button", { name: "Chat", exact: true }).first().or(page.getByRole("link", { name: "Chat", exact: true }).first()).first().click();
    await page.waitForTimeout(1200);
    await say("Start a file plants.md in your folder: basil, water on Tuesday; mint, cut back on Friday. Then tell me in one sentence what is in it.");
    await page.getByRole("button", { name: "Allow", exact: true }).waitFor({ timeout: 90_000 });
    await page.waitForTimeout(600);
    await shot("allow");
    await page.getByRole("button", { name: "Allow", exact: true }).click();
    await idle();
    await shot("chat");
  }

  if (wanted.includes("th")) {
    await page.goto("about:blank");
    await open("", 300);
    await page.evaluate(() => localStorage.setItem("purrbot-lang", "th"));
    await page.reload();
    const manee = await member("Manee");
    await open(`/w/clowder/${manee.id}`, 1500);
    console.log(page.url(), (await page.locator("body").innerText()).slice(0, 600).replace(/\n+/g, " / "));
    await shot("th");
  }
};
