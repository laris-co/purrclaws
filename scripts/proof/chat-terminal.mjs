// #48, chat 6: the same session in the chat, in the Terminal with the engine's own program, and in the chat again: one talk.
import { HOME, kit, sleep } from "./chat-kit.mjs";

const ENGINES = process.env.ENGINE ? [process.env.ENGINE] : ["thClaws", "omp"];

export default async (all) => {
  const k = await kit(all, "chat-terminal");
  const { see, page } = k;
  for (const [n, engine] of ENGINES.entries()) {
    console.log(`— ${engine}`);
    const dir = await k.folder(`${HOME}/terminal-${engine.toLowerCase()}`);
    const c = k.chat();
    await c.begin(dir, engine);
    await c.ask("My cat is called Pebble. Answer only: noted.");
    const id = c.id();
    const texts = async () => (await k.api(`/api/sessions/${id}`)).flatMap((m) => m.blocks.filter((b) => b.type === "text").map((b) => `${m.role}: ${b.text}`));

    await page.getByRole("button", { name: "Terminal", exact: true }).or(page.getByText("Terminal", { exact: true })).first().click();
    const running = await k.until(async () => (await k.api("/api/info")).terminals.find((t) => t.key === id && t.running), 20_000);
    const program = () => k.sh(`pgrep -a -f -- '--resume ${id}' | grep -v pgrep || true`);
    see(`${engine}: the Terminal runs the engine's own program on this session`, running && (await program()).includes(id), (await program()).split("\n")[0]);
    await sleep(5000);
    await page.locator("canvas").first().click();
    await page.keyboard.type("What is my cat called, and which letter does the name begin with? One line.");
    await sleep(500);
    await page.keyboard.press("Enter");
    // its answer is in the engine's own file; our page shows a canvas. thClaws: .thclaws/state/sessions, omp: its own folder
    const own = () => k.sh(`f=$(find ${dir}/.thclaws /home/purr/.omp /home/purr/.purrbot/omp -name '*${id}*.jsonl' 2>/dev/null | head -1); tail -n +2 "$f" | grep -c Pebble`);
    see(`${engine}: a question typed there is answered`, await k.until(async () => Number(await own()) >= (engine === "omp" ? 3 : 2), 60_000, 500), `${await own()} lines name her`);
    await sleep(1500);
    if (n < 2) await all.shot(`terminal-${engine.toLowerCase()}`);
    // the chat may not write now
    const busy = await k.api("/api/turn", { method: "POST", body: { prompt: "hi", cwd: dir, sessionId: id } });
    see(`${engine}: while it runs the chat is told who writes`, /terminal/i.test(busy.error ?? ""), busy.error);

    await page.getByRole("button", { name: "Chat", exact: true }).or(page.getByText("Chat", { exact: true })).first().click();
    see(`${engine}: back in the chat the program has ended`, await k.until(async () => !(await program()), 10_000));
    see(`${engine}: what was typed in the terminal is in the chat`, await page.getByText(/which letter does the name begin with/).first().waitFor({ timeout: 15_000 }).then(() => true, () => false));
    const a = await c.ask("Which question about her did I ask you just now? Repeat it word by word.");
    see(`${engine}: the next message knows of it`, /letter/i.test(a) && c.id() === id, a);
    const t = await texts();
    see(`${engine}: one talk, in order, nothing twice`, t.filter((x) => /which letter does the name/.test(x) && x.startsWith("user")).length === 1 && t.findIndex((x) => /noted/i.test(x)) < t.findIndex((x) => /which letter/.test(x)), `${t.length} texts`);
    if (n < 2) await all.shot(`chat-again-${engine.toLowerCase()}`);
  }
  k.done();
};
