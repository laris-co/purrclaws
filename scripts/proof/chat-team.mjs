// #48, chat 7: the team from the charter. Siam (thClaws) and Supha (omp) answer as themselves; a room with all five and one
// question; a task given to one of them; the send bar (Ctrl+J) reaches the talk in a bot's worktree.
// PART=people,room,task,worktree runs only some of them.
import { HOME, kit } from "./chat-kit.mjs";

const PARTS = (process.env.PART ?? "people,room,task,worktree").split(",");
const FIVE = ["Siam", "Supha", "Korat", "Manee", "Konja"];

export default async (all) => {
  const k = await kit(all, "chat-team");
  const { see, page } = k;
  const team = async (ws) => {
    await k.go("/");
    await page.evaluate((w) => localStorage.setItem("purrbot-workspace", w), ws);
  };
  await team("clowder");

  if (PARTS.includes("people"))
    for (const [name, engine] of [["Siam", "thclaws"], ["Supha", "omp"]]) {
      await k.go(`/wbot/clowder-${name.toLowerCase()}`);
      await page.getByRole("link", { name: "New chat" }).last().click();
      await page.locator("textarea").last().waitFor();
      const c = k.chat();
      const a = await c.ask("Who are you, and who builds things in this team? One line, no tools.");
      const id = c.id();
      const row = (await k.api("/api/sessions?limit=200")).find((s) => s.sessionId === c.id());
      see(`${name} answers as itself, on ${engine}, at home`, a.includes(name) && /Supha/.test(a) && row?.engine === engine && row?.cwd === `/home/purr/team/${name.toLowerCase()}`, a);
      await k.go(`/wbot/clowder-${name.toLowerCase()}`);
      const first = page.getByText("Sessions", { exact: true }).last().locator("xpath=following::*[contains(text(),'who builds things in this team')][1]");
      see(`${name}: the talk is the first on its page`, await first.click({ timeout: 10_000 }).then(() => k.until(() => c.id() === id, 3000), () => false));
    }

  if (PARTS.includes("room")) {
    await k.go("/rooms");
    await page.getByRole("button", { name: "New", exact: true }).click();
    await page.getByPlaceholder("Room name (optional)").fill("A name for the kitten");
    for (const n of FIVE) await page.locator("button[aria-pressed]").filter({ hasText: n }).first().click();
    await page.getByRole("button", { name: "Create room (5)" }).click();
    const box = page.locator("textarea").last();
    await box.waitFor();
    await box.fill("A kitten is born, grey as rain. Each of you: one name for it, and why, in one short line. No tools. Do not take a name that was said already.");
    await page.keyboard.press("Enter");
    const id = await k.until(() => page.url().match(/rooms\/([^/?]+)/)?.[1], 10_000);
    const room = await k.until(async () => {
      const r = await k.api(`/api/rooms/${id}`);
      return !r.busy && r.messages.length >= 6 && r;
    }, 240_000, 700);
    const said = (room?.messages ?? (await k.api(`/api/rooms/${id}`)).messages).filter((m) => m.from !== "you");
    see("all five answer in the room, each once and in their own words", FIVE.every((n) => said.filter((m) => m.name === n && m.text.length > 4 && !m.error).length === 1) && new Set(said.map((m) => m.text)).size === 5, said.map((m) => `${m.name}: ${m.text.split("\n")[0].slice(0, 60)}`).join(" | "));
    see("on both engines", new Set(said.map((m) => m.engine)).size === 2, said.map((m) => `${m.name} ${m.engine}`).join(", "));
    const shown = await k.until(async () => (await page.locator("[data-engine]").count()) === 5, 10_000);
    see("and the room shows them without a reload", shown, `${await page.locator("[data-engine]").count()} answers on the page`);
    await all.shot("room");
  }

  if (PARTS.includes("task")) {
    await k.sh("mv /home/purr/team/korat/menu.md /home/purr/chats/old-menu 2>/dev/null; printf 'tea 40\\ncoffee 55\\ncake 65\\n' > /home/purr/team/korat/prices.txt");
    await k.go("/tasks");
    const title = `Which is dearest? ${Date.now() % 100000}`;
    await page.getByLabel("Task", { exact: true }).fill(title);
    await page.getByLabel("Detail").fill("Read prices.txt with your read tool and answer in one line. Write nothing.");
    await page.getByLabel("Which bot does it").first().selectOption({ label: "Korat" });
    await page.getByRole("button", { name: "Run now" }).click();
    const t = await k.until(async () => (await k.api("/api/tasks?workspace=clowder")).find((x) => x.title === title && ["done", "failed"].includes(x.status)), 150_000, 700);
    see("a task given to Korat is done, with the report", t?.status === "done" && /cake/i.test(t.result ?? "") && /65/.test(t.result), t?.result);
    await page.getByText(title).first().click();
    see("the board shows it under Done", await page.getByText(/cake/i).first().waitFor({ timeout: 10_000 }).then(() => true, () => false));
    await page.getByRole("button", { name: "open session" }).first().click();
    see("and opens its talk", await page.getByText(/prices\.txt/).first().waitFor({ timeout: 10_000 }).then(() => /\/s\//.test(page.url()), () => false));
  }

  if (PARTS.includes("worktree")) {
    const repo = `${HOME}/shop`;
    await k.folder(repo, { "README.md": "# The shop\n", ".gitignore": "wt/\n" });
    const g = "git -c user.name=demo -c user.email=demo@example.com";
    await k.sh(`cd ${repo} && ${g} init -q -b main && ${g} add -A && ${g} commit -qm "The shop" && ${g} worktree add -q -b price-list wt/price-list main && printf 'tea 40\\ncoffee 55\\n' > wt/price-list/prices.txt`);
    const shop = { id: "shop", name: "The shop", kind: "team", source: { type: "manual", path: "" }, importedAt: "2026-12-01T00:00:00.000Z", teams: [], bots: [{ id: "shop", name: "Shop", title: "Keeps the price list", cwd: repo }] };
    await k.sh(`mkdir -p ~/.config/purrbot/workspaces && printf %s '${JSON.stringify(shop)}' > ~/.config/purrbot/workspaces/shop.json`);
    const talk = async (cwd, prompt) => {
      const r = await all.page.request.fetch(`${all.base}/api/turn`, { method: "POST", data: { prompt, cwd, workspace: "shop", bot: "shop", engine: "omp" }, timeout: 170_000 });
      return (await r.text()).match(/"sessionId":"([0-9a-f-]{36})"/)?.[1];
    };
    const wt = await talk(`${repo}/wt/price-list`, "You keep prices.txt in this folder. Answer with one word: ready");
    const main = await talk(repo, "You are the main talk of the shop. Answer with one word: ready");
    await team("shop");
    await k.go("/");
    await page.waitForTimeout(1200);
    await page.keyboard.press("Control+j");
    await page.getByText("price-list", { exact: true }).last().click({ timeout: 15_000 });
    await page.keyboard.type("What does coffee cost? Read the file. One short line.");
    await all.shot("send-bar");
    await page.keyboard.press("Enter");
    see("the send bar sends a line into the worktree's talk", await page.getByText("answering in a one-shot turn").waitFor({ timeout: 20_000 }).then(() => true, () => false));
    const text = async (id) => JSON.stringify(await k.api(`/api/sessions/${id}`));
    see("it is answered there, with what is in the worktree", await k.until(async () => /\b55\b/.test((await k.api(`/api/sessions/${wt}`)).filter((m) => m.role === "assistant").flatMap((m) => m.blocks.map((b) => (b.type === "text" ? b.text : ""))).join("\n")), 90_000, 700));
    see("and the main talk heard nothing of it", !(await text(main)).includes("coffee"));
    await team("clowder");
    await k.api("/api/workspaces/shop", { method: "DELETE" });
  }
  k.done();
};
