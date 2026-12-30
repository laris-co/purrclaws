// #48, chat 10: two people and five chats at the same time. The admin has four (two on each engine), Mai one; each is told a
// word of its own and must say that word and no other. Nobody waits for somebody else, and Mai's second chat is told why not.
import { HOME, kit } from "./chat-kit.mjs";
import { person } from "./chat-person.mjs";

// made up, so a story about one of them does not use another by itself
const WORDS = ["vellumtor", "brimquaz", "klorvin", "dandrusk", "elvaneth"];

export default async (all) => {
  const k = await kit(all, "chat-crowd");
  const { see } = k;
  const mai = await person(all, "mai", "Mai");
  const chats = [];
  for (const [n, engine] of ["thClaws", "omp", "thClaws", "omp"].entries()) {
    const dir = await k.folder(`${HOME}/crowd-${n + 1}`, { "word.txt": `${WORDS[n]}\n` });
    const c = k.chat(await all.context.newPage());
    await c.begin(dir, engine);
    chats.push({ who: `admin, ${engine}`, c, word: WORDS[n], ask: "Read word.txt with your read tool. Then write a story of about 150 words around that word, and end with the word alone on the last line." });
  }
  await k.go("/new", mai.page, mai.at);
  await mai.page.locator("main a[href*='bot=']").filter({ hasText: "Siam" }).first().click();
  chats.push({ who: "Mai, Siam", c: k.chat(mai.page), word: WORDS[4], ask: `Without tools: write a story of about 150 words around the word ${WORDS[4]}, and end with the word alone on the last line.` });

  const at = Date.now();
  await Promise.all(chats.map((x) => x.c.say(x.ask)));
  let most = 0;
  const watch = setInterval(async () => (most = Math.max(most, (await k.api("/api/working").catch(() => [])).length)), 150);
  // while hers runs, a second one of hers
  await k.until(async () => (await mai.get("/api/working")).body?.length, 20_000);
  const second = await mai.get("/api/turn", { method: "POST", body: { prompt: "hi", workspace: "clowder", bot: "clowder-supha" } });
  await Promise.all(
    chats.map(async (x) => {
      await x.c.over(180_000);
      x.s = ((Date.now() - at) / 1000).toFixed(1);
      x.said = (await k.until(x.c.answer, 8000)) || "";
    }),
  );
  clearInterval(watch);
  see("all five ran at the same time", most === 5, `${most} at once`);
  see("Mai's second chat at the same time is told why not", second.status === 429 && /one chat at a time/.test(second.body.error), second.body?.error ?? second.status);
  for (const x of chats) {
    const others = WORDS.filter((w) => w !== x.word && x.said.toLowerCase().includes(w));
    see(`${x.who}: its own word, and nobody else's`, x.said.toLowerCase().includes(x.word) && !others.length, `${x.word}, ${x.s} s, ${x.said.length} letters`);
  }
  const ids = chats.map((x) => x.c.id());
  see("five sessions, each with its owner", new Set(ids).size === 5 && (await k.api("/api/sessions?limit=200")).filter((s) => ids.includes(s.sessionId) && s.owner === "mai").length === 1);
  const hers = (await mai.get("/api/sessions")).body.map((s) => s.sessionId);
  see("Mai sees hers and none of the admin's", hers.includes(ids[4]) && !ids.slice(0, 4).some((i) => hers.includes(i)));
  see("and is told no when she asks for one", (await mai.get(`/api/sessions/${ids[0]}`)).status === 403);
  await k.go("/chats");
  await all.page.waitForTimeout(1500);
  await all.shot("crowd");
  k.done();
};
