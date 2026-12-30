// #58: a room with real GLM where one member runs on thClaws and one on omp: the engine that answered stands beside its name.
// It makes the team itself, so it wants a server that has none called "Check team".
export default async ({ page, open, shot, api }) => {
  const post = (path, body) => api(path, { method: "POST", body });
  await post("/api/workspaces/new", { name: "Check team" });
  await post("/api/bots", { workspace: "check-team", name: "Mali", id: "mali", engine: "thclaws" });
  await post("/api/bots", { workspace: "check-team", name: "Krit", id: "krit", engine: "omp" });
  await page.addInitScript(() => localStorage.setItem("purrbot-workspace", "check-team"));
  const room = await post("/api/rooms", { workspace: "check-team", members: ["mali", "krit"], name: "Ping room" });
  await post(`/api/rooms/${room.id}/messages`, { text: "Each of you: answer with one word, PONG. Do not use tools." });
  let r;
  for (const end = Date.now() + 120_000; Date.now() < end; await page.waitForTimeout(700)) {
    r = await api(`/api/rooms/${room.id}`);
    if (!r.busy && r.messages.length >= 3) break;
  }
  console.log("in the room:", r.messages.map((m) => `${m.name} [${m.engine ?? "-"}]: ${m.text.slice(0, 80)}`).join(" | "));
  await open(`/rooms/${room.id}`, 1800);
  await shot("room");
};
