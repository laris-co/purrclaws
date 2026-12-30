// #48, chat 3: Stop in the middle of a long answer and in the middle of a command. It ends at once, the command's program is
// gone, and the next message continues the talk.   ENGINE=omp runs one engine.
import { HOME, kit, sleep } from "./chat-kit.mjs";

const ENGINES = process.env.ENGINE ? [process.env.ENGINE] : ["thClaws", "omp"];

export default async (all) => {
  const k = await kit(all, "chat-stop");
  const { see } = k;
  for (const [n, engine] of ENGINES.entries()) {
    console.log(`— ${engine}`);
    const dir = await k.folder(`${HOME}/stop-${engine.toLowerCase()}`);
    const c = k.chat();
    /** press Stop; ms until the server has let go of the session */
    const stop = async () => {
      const at = Date.now();
      await c.stop();
      await k.until(async () => !(await k.api("/api/working")).includes(c.id()), 30_000, 40);
      return Date.now() - at;
    };

    await c.begin(dir, engine);
    await c.say("Without any tool: count from 1 to 2718, every number on its own line, nothing else.");
    await k.until(async () => (await c.answer()).length > 250);
    const id = c.id();
    const half = await c.answer();
    const ms = await stop();
    see(`${engine}: Stop ends a long answer at once`, ms < 1500 && half.length > 250, `${ms} ms, ${half.length} letters were there`);
    await sleep(1500);
    see(`${engine}: what it wrote so far stays`, (await c.answer()).startsWith(half.slice(0, 200)) && half.length > 250 && (await c.answer()).length < 9000, `${(await c.answer()).length} letters`);
    // without tools: a model that lost the talk looks for it in the files of its folder, and finds it
    const name = await c.ask("Without any tool: up to which number should you count? Only the number.");
    see(`${engine}: the next message continues the talk`, /2[, ]?718/.test(name) && c.id() === id, name);

    // a command, and a program that it starts
    const secs = 311 + n;
    await c.say(`Run exactly this with your shell tool, in the foreground, with a timeout of 400 seconds: sh -c 'sleep ${secs}; echo late'`);
    const card = await c.card();
    if (!card) throw new Error(`no card: ${await c.answer()}`);
    await card.allow.click();
    const runs = () => k.sh(`pgrep -x -a sleep | grep -w ${secs} || true`);
    see(`${engine}: the command runs`, await k.until(runs, 20_000), await runs());
    await sleep(800);
    if (n === 0) await all.shot("running");
    // the next message right behind Stop, as a person does who changed their mind
    const at = Date.now();
    await c.stop();
    await c.say("Without any tool: up to which number should you count at first, and how many seconds should that command have slept? Short.");
    const gone = await k.until(async () => !(await runs()), 8000, 50);
    see(`${engine}: Stop ends the command, and its program is gone`, gone && Date.now() - at < 3000, `${Date.now() - at} ms`);
    await k.until(async () => /2[, ]?718/.test(await c.answer()) && !(await c.busy()), 60_000);
    const word = await c.answer();
    see(`${engine}: a message sent right behind Stop is answered, in the same talk`, /2[, ]?718/.test(word) && word.includes(String(secs)) && c.id() === id, word);
    const said = (await k.api(`/api/sessions/${id}`)).filter((m) => m.role === "user" && m.blocks.some((b) => b.type === "text")).length;
    see(`${engine}: all four messages are in one session`, said === 4, said);
    if (n === 0) await all.shot("goes-on");
  }
  k.done();
};
