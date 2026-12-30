// #48, chat 4: close the tab while it answers and come back: the answer is there, or it still comes in; a card that waits is
// there too and can be answered; and a turn can be stopped by who came back.
// Then PART=before and PART=after around a restart of the server (scripts/proof/chats.sh): the model still remembers.
import { HOME, kit, sleep } from "./chat-kit.mjs";

const ENGINES = process.env.ENGINE ? [process.env.ENGINE] : ["thClaws", "omp"];
const PART = process.env.PART ?? "away";

export default async (all) => {
  const k = await kit(all, `chat-${PART}`);
  const { see } = k;
  const words = { thClaws: "marmalade", omp: "tangerine" };
  for (const [n, engine] of ENGINES.entries()) {
    console.log(`— ${engine}`);
    const dir = `${HOME}/away-${engine.toLowerCase()}`;
    if (PART === "before") {
      await k.folder(dir);
      const c = k.chat();
      await c.begin(dir, engine);
      const a = await c.ask(`The password is ${words[engine]}. Answer only: kept.`);
      see(`${engine}: a word is told`, /kept/i.test(a), a);
      continue;
    }
    if (PART === "after") {
      const s = (await k.api("/api/sessions?limit=200")).filter((x) => x.cwd === dir).sort((a, b) => b.lastModified - a.lastModified)[0];
      see(`${engine}: the session is in the list after a restart`, s);
      const c = k.chat();
      await k.go(`/s/${s.sessionId}`);
      await all.page.getByText(words[engine]).first().waitFor({ timeout: 20_000 });
      const a = await c.ask("What is the password? One word.");
      see(`${engine}: the talk goes on after a restart, and the model remembers`, a.toLowerCase().includes(words[engine]) && c.id() === s.sessionId, a);
      if (n === 0) await all.shot("after-restart");
      continue;
    }

    await k.folder(dir);
    // the tab is closed for good, long before the end; the answer is written without it
    const tab = await all.context.newPage();
    let c = k.chat(tab);
    await c.begin(dir, engine);
    await c.say("Without tools: count from 1 to 40, each number on its own line with the name of an animal. Then write as the last line: THE END.");
    await k.until(async () => (await c.answer()).length > 20);
    const id = c.id();
    await tab.close();
    // back while it still answers
    c = k.chat();
    await k.go(`/s/${id}`);
    await all.page.getByText(/count from 1 to 40/).first().waitFor({ timeout: 20_000 });
    const still = await k.until(async () => /still answering|still writing/i.test(await c.text()), 4000, 100);
    const working = (await k.api("/api/working")).includes(id);
    see(`${engine}: who comes back sees that it still answers`, still || !working, still ? "still answering" : "it had ended already");
    if (still && n === 0) await all.shot("still");
    const came = await k.until(async () => /THE END/.test(await c.answer()), 90_000);
    see(`${engine}: the answer is there, without a reload`, came, (await c.answer()).slice(-60));
    await k.go(`/s/${id}`);
    await all.page.getByText(/THE END/).last().waitFor({ timeout: 15_000 });
    const texts = (await k.api(`/api/sessions/${id}`)).flatMap((m) => (m.role === "assistant" ? m.blocks.filter((b) => b.type === "text").map((b) => b.text) : [])).join("\n");
    const all40 = Array.from({ length: 40 }, (_, i) => new RegExp(`(^|\\D)${i + 1}(\\D|$)`, "m").test(texts)).filter(Boolean).length;
    see(`${engine}: whole, and once`, all40 === 40 && texts.split("THE END").length === 2 && (await all.page.locator(".md:not(.md-user)", { hasText: "THE END" }).count()) === 1, `${all40} of 40 lines`);

    // a card waits; the tab is closed; who comes back finds it
    const tab2 = await all.context.newPage();
    c = k.chat(tab2);
    await k.go(`/s/${id}`, tab2);
    await tab2.getByText(/THE END/).last().waitFor({ timeout: 15_000 });
    await c.say("With your write tool write back.txt with the word again.");
    await c.card();
    await tab2.close();
    c = k.chat();
    await k.go(`/s/${id}`);
    let card = await c.card(15_000);
    see(`${engine}: a card that waited is there for who comes back`, card && /back\.txt/.test(card.shown));
    if (card) await card.allow.click();
    see(`${engine}: and Allow still counts`, await k.until(async () => (await k.file(`${dir}/back.txt`))?.trim() === "again", 20_000));
    await k.until(async () => !(await k.api("/api/working")).includes(id));

    // Stop, by who came back
    const tab3 = await all.context.newPage();
    c = k.chat(tab3);
    await k.go(`/s/${id}`, tab3);
    await tab3.getByText(/back\.txt/).last().waitFor({ timeout: 15_000 });
    await c.say("Without tools: write 3000 words about the history of tea. Begin at once.");
    await k.until(async () => (await k.api("/api/working")).includes(id));
    await sleep(2500);
    await tab3.close();
    c = k.chat();
    await k.go(`/s/${id}`);
    const can = await all.page.getByRole("button", { name: "Stop the turn" }).first().waitFor({ timeout: 10_000 }).then(() => true, () => false);
    if (can) await c.stop();
    see(`${engine}: who comes back can stop it`, can && (await k.until(async () => !(await k.api("/api/working")).includes(id), 5000, 50)));
    if (!can) await k.api("/api/turn/stop", { method: "POST", body: { sessionId: id } });
  }
  k.done();
};
