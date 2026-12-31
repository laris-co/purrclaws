// Three things the page got wrong: a second terminal showed the first one's text, a turn waiting at a card said it was
// running, and a Thai reader got English before signing in (and no word about a dead pairing link).
//   up -e PURRCLAWS_CONTAINER=1 -e PURRCLAWS_FAKE_ENGINE=1, a pairing link in the log, then up shot this
export default async ({ page, context, open, shot, say, api, base, outDir }) => {
  const go = async (hash, ms) => {
    await page.evaluate((h) => (location.hash = h), hash);
    await page.waitForTimeout(ms);
  };
  await open("/new?cwd=/home/purr/a&view=terminal", 7000);
  await page.keyboard.type("/help");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(3000);
  await go("/chats", 800);
  await go("/new?cwd=/home/purr/b&view=terminal", 7000);
  await shot("second-terminal", { clip: { x: 260, y: 56, width: 840, height: 620 } });

  await api("/api/prefs", { method: "PUT", body: { engine: { "/home/purr/c": "fake" } } });
  await open("/new?cwd=/home/purr/c", 1500);
  await say("write note.txt");
  await page.getByText("Waiting for your OK", { exact: false }).waitFor({ timeout: 20000 });
  await page.waitForTimeout(2500);
  const card = await page.getByRole("button", { name: "Deny" }).first().boundingBox();
  await shot("waiting", { clip: { x: 260, y: Math.max(0, card.y - 190), width: 840, height: 300 } });

  const thai = await context.browser().newContext({ viewport: { width: 520, height: 420 }, deviceScaleFactor: 2, locale: "th-TH", extraHTTPHeaders: { "x-forwarded-for": "198.51.100.9" } });
  // (a visitor from another computer: this one is the owner's)
  const visitor = await thai.newPage();
  await visitor.goto(`${base}/?pair=an-old-one`);
  await visitor.waitForTimeout(800);
  await visitor.screenshot({ path: `${outDir}/sign-in-th.png` });
  await thai.close();
};
