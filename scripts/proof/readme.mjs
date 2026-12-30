// The pictures of README.md and README.th.md, from a fresh install with the team that comes with it (real thClaws and omp).
// A narrow window is the phone.
const phone = Number((process.env.SIZE ?? "").split("x")[0] || 1360) < 640;
const wanted = phone ? ["phone"] : ["team", "chat", "th"];

export default async ({ page, open, shot, say, idle }) => {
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

  // the team page as somebody reads it who picked Thai in Settings
  if (wanted.includes("th")) {
    await open("", 300);
    await page.evaluate(() => localStorage.setItem("purrbot-lang", "th"));
    await page.reload();
    await open("/team", 1500);
    await shot("team-th");
  }

  // SIZE=390x844: the phone's home, while a chat waits for a yes
  if (wanted.includes("phone")) {
    await open("/", 1800);
    await shot("phone");
  }
};
