// Settings > Engines where the install has no `pass`: no second key is offered that no turn could read.
//   up -e PURRCLAWS_CONTAINER=1, a pairing link in the log, then up shot scripts/proof/no-pass.mjs docs/proof/mend-keys
export default async ({ page, open, shot }) => {
  await open("/settings?s=engines", 2500);
  const card = page.getByText("More GLM keys", { exact: true }).locator("xpath=ancestor::div[contains(@class,'rounded')][1]");
  await card.scrollIntoViewIfNeeded();
  console.log("Add a key buttons:", await page.getByRole("button", { name: "Add a key" }).count());
  const box = await card.boundingBox();
  await shot("no-pass", { clip: { x: box.x - 16, y: box.y - 16, width: box.width + 32, height: box.height + 32 } });
};
