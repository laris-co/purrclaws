// The link for a new person carries the port the computer has (PURRCLAWS_PORT), not the one the server has inside.
//   up -e PURRCLAWS_PORT=4872, then up shot scripts/proof/invite-link.mjs docs/proof/mend-links
export default async ({ page, open, shot, api }) => {
  for (const u of await api("/api/users")) await api(`/api/users/${u.id}`, { method: "DELETE" });
  await open("/settings?s=people");
  await page.getByLabel("Sign-in name", { exact: true }).fill("mai");
  await page.getByRole("button", { name: "Make link" }).click();
  const link = page.getByLabel("Invite link", { exact: true });
  await link.waitFor();
  console.log("link:", (await link.inputValue()).replace(/invite=.*/, "invite=…"));
  await link.scrollIntoViewIfNeeded();
  // the key itself stays out of the picture, and the QR code that holds it
  await link.evaluate((i) => (i.value = i.value.replace(/invite=.*/, "invite=…")));
  const box = await link.boundingBox();
  await shot("invite-link", { clip: { x: box.x - 40, y: box.y - 170, width: box.width + 80, height: box.height + 190 } });
};
