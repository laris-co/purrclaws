// #54 #55: members of both engines at work in herdr panes, a second machine beside them; the Live board and the chat say
// where each talk is. The panes (team "cafe", a saved machine "second") were made before.
export default async ({ page, open, shot, api }) => {
  await page.addInitScript(() => localStorage.setItem("purrbot-workspace", "cafe"));
  const panes = await api("/api/herdr?fresh=1");
  console.log(panes.map((a) => `${a.cwd.split("/").pop()} ${a.status} ${a.hsession} ${a.pane}`).join(" | "));
  const machines = await api("/api/machines");
  console.log(machines.map((m) => `${m.label} ok=${m.ok} ${m.agents.length}`).join(" | "));
  await open("/herdr", 6000);
  await shot("live", { clip: { x: 0, y: 0, width: 1360, height: 820 } });
  await open(`/s/${panes.find((a) => a.cwd.endsWith("/mali")).sessionId}`, 3000);
  await shot("chat", { clip: { x: 260, y: 556, width: 1100, height: 304 } });
};
