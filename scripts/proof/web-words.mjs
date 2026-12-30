// #16: the page says what really runs. Settings > Engines in English and in Thai, a new chat, and a chat on a phone.
//   LOOK=classic|purple|claude|oracle  SIZE=390x844 for the phone's pictures
export default async ({ page, open, shot }) => {
  const phone = page.viewportSize().width < 500;
  const lang = async (l) => {
    await page.evaluate((v) => localStorage.setItem("purrbot-lang", v), l);
    await page.reload({ waitUntil: "load" });
    await page.waitForTimeout(1200);
  };
  await open("/settings", 1500);
  await page.getByRole("button", { name: "Test now" }).click();
  await page.waitForTimeout(2500);
  await shot(phone ? "phone-settings" : "settings-engines-en");
  await lang("th");
  await shot(phone ? "phone-settings-th" : "settings-engines-th");
  await lang("en");
  await open("/new?cwd=/home/purr/hello", 1500);
  if (!phone) {
    await page.getByRole("button", { name: "Engine", exact: true }).click();
    await page.waitForTimeout(400);
  }
  await shot(phone ? "phone-new-chat" : "new-chat");
};
