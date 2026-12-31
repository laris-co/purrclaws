// #45: "Pair a phone" in a container, seen by somebody who is not at the computer: what to type there, no button that answers
// 403. PURRCLAWS_CONTAINER=1 on the server; SIZE=390x844. A header a proxy would add makes this browser a phone.
export default async ({ page, context, open, shot, api }) => {
  const { token } = await api("/api/pair", { method: "POST", body: {} });
  const phone = async () => {
    await context.setExtraHTTPHeaders({ "x-forwarded-for": "198.51.100.9", authorization: `Bearer ${token}` });
    await open("/pair");
    await page.reload();
    await page.waitForTimeout(900);
  };
  await phone();
  await shot("away-no-address", { fullPage: true });
  await context.setExtraHTTPHeaders({});
  await api("/api/pair", { method: "POST", body: { base: "https://computer.example.ts.net" } });
  await phone();
  await page.getByText("docker compose exec purrclaws purrbot pair --new").scrollIntoViewIfNeeded();
  await page.mouse.wheel(0, 400);
  await page.waitForTimeout(400);
  await shot("away-code");
};
