// #62: a failed turn says why under its error, and the panel under the composer shows the line that was decided on. The
// health route is asked only for a failed turn, or when the panel is opened. Runs on the scripted engine (no model):
//   up -e PURRCLAWS_FAKE_ENGINE=1 ; up shot scripts/proof/health-panel.mjs docs/proof/62-health
// LANGUAGE=th: Thai. SIZE and SCHEME as for every scenario.
export default async ({ page, shot, open, api }) => {
  const th = process.env.LANGUAGE === "th";
  if (th) await page.addInitScript(() => localStorage.setItem("purrbot-lang", "th"));
  // the page keeps its own light or dark: the browser's scheme alone does not turn it
  if (process.env.SCHEME === "dark") await page.addInitScript(() => localStorage.setItem("purrbot-theme", "dark"));
  const asked = [];
  page.on("request", (r) => r.url().includes("/health") && asked.push(new URL(r.url()).pathname));
  const turn = async (prompt) => {
    const out = await api("/api/turn", { method: "POST", body: { prompt, cwd: "/home/purr", engine: "fake" } });
    return JSON.parse(String(out).split("\n")[0]).sessionId;
  };
  const good = await turn("hello");
  await open(`/s/${good}`, 2500);
  console.log("an answered talk, panel shut: health asked", asked.length, "times");
  await page.locator("button[aria-expanded]", { hasText: "Fake" }).click();
  await page.waitForTimeout(800);
  console.log("panel opened: health asked", asked.length, "time(s)");
  await page.keyboard.press("Escape");

  const bad = await turn("please fail");
  await open(`/s/${bad}`, 2500);
  const why = page.getByRole("button", { name: th ? /^เพราะ:/ : /^Why:/ });
  console.log("under the error:", await why.innerText());
  if (!th) await shot(`failed-${process.env.SIZE ?? "wide"}-${process.env.SCHEME ?? "light"}-line`);
  await why.click();
  await page.waitForTimeout(500);
  await shot(`failed-${process.env.SIZE ?? "wide"}-${process.env.SCHEME ?? "light"}${th ? "-th" : ""}`);
};
