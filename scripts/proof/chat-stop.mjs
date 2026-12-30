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
    await c.say("Without any tool: tell me a very long story, at least 3000 words, about a lighthouse keeper named Tamarind. Begin at once.");
    await k.until(async () => (await c.answer()).length > 250);
    // the next message right behind Stop, as a person does who changed their mind
    const ms = await stop();
    const half = await c.answer();
    see(`${engine}: Stop ends a long answer at once`, ms < 1500 && half.length < 9000, `${ms} ms, ${half.length} letters were there`);
    await sleep(1500);
    see(`${engine}: what it wrote so far stays`, (await c.answer()).startsWith(half.slice(0, 80)) && half.length > 200);
    const name = await c.ask("What was the keeper's name? One word.");
    see(`${engine}: the next message continues the talk`, /tamarind/i.test(name), name);

    // a command, and a program that it starts
    const secs = 611 + n;
    await c.say(`Run exactly this with your shell tool, in the foreground: sh -c 'sleep ${secs}; echo late'`);
    const card = await c.card();
    await card.allow.click();
    const runs = () => k.sh(`pgrep -x -a sleep | grep -w ${secs} || true`);
    see(`${engine}: the command runs`, await k.until(runs, 20_000), await runs());
    await sleep(800);
    if (n === 0) await all.shot("running");
    const ms2 = await stop();
    const gone = await k.until(async () => !(await runs()), 5000, 50);
    see(`${engine}: Stop ends the command, and its program is gone`, gone && ms2 < 3000, `${ms2} ms`);
    // sent without a pause: the page must not lose it
    const word = await c.ask("Do not run it again. What is the name of the lighthouse keeper, and how many seconds should that command have slept? Short.");
    see(`${engine}: and the talk goes on`, /tamarind/i.test(word) && word.includes(String(secs)), word);
    if (n === 0) await all.shot("goes-on");
  }
  k.done();
};
