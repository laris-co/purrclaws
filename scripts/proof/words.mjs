// #106: what a Thai reader sees in a container. A refused key said in Thai without the service's Chinese sentence, and on
// a phone "Today" counting the team's five cats while a folder outside the team has a chat too. Run with SIZE=390x844.
export default async ({ page, open, shot, api }) => {
  await open("/", 800);
  // a chat in a folder that is no team member's; its key is refused
  const turn = await page.evaluate(async () => (await fetch("/api/turn", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ prompt: "นับของในร้านให้หน่อย", cwd: "/home/purr/shop", origin: "human" }) })).text());
  console.log(turn.slice(0, 1500));
  const id = turn.match(/"sessionId":"([0-9a-f-]{36})"/)?.[1] ?? turn.match(/"id":"([0-9a-f-]{36})"/)?.[1];
  await page.evaluate(() => {
    localStorage.setItem("purrbot-lang", "th");
    localStorage.setItem("purrbot-workspace", "clowder");
  });
  await page.reload({ waitUntil: "load" });
  await open("/", 1800);
  await shot("today-th");
  // the same refusal as the reader of the chat meets it
  await open("/new?cwd=/home/purr/hello", 1500);
  await page.locator("textarea").first().fill("สวัสดี");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(8000);
  await shot("refused-key-th");
  console.log("session", id);
};
