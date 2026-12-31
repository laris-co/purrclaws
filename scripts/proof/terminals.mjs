// One terminal opened after another shows its own screen only: the first one's text stayed in the blank parts of the
// next (ghostty-web's WebAssembly memory, used again). No model call: the programs only start.
export default async ({ page, open, shot }) => {
  const go = async (hash, ms) => {
    await page.evaluate((h) => (location.hash = h), hash);
    await page.waitForTimeout(ms);
  };
  await open("/new?cwd=/home/purr/a&view=terminal", 7000);
  // a screen full of its own words
  await page.keyboard.type("/help");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(3000);
  await shot("first");
  await go("/chats", 800);
  await go("/new?cwd=/home/purr/b&view=terminal", 7000);
  await shot("second");
};
