// Shared by the chat scenarios (chat-*.mjs): what a person does in a chat, and a list of what was seen.
//   const k = await kit(everything a scenario gets);  ... k.see("the file is there", k.file("a.txt") === "x"); ... k.done();
// `see` writes one line per thing it looked at and goes on; `done` fails the run when one of them was not so.
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";

const BOX = "http://127.0.0.1:4750/";
const WORD = process.env.BOX ?? "purr";
export const HOME = "/home/purr/chats";
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export const kit = async ({ page, api, base, outDir }, name) => {
  const look = process.env.LOOK ? `?look=${process.env.LOOK}` : "";
  /** a page loaded anew at this place of the app (another place on the same address alone would not load it again) */
  const go = async (hash, p = page, at = base) => {
    await p.goto("about:blank");
    await p.goto(`${at}/${look}#${hash}`, { waitUntil: "load" });
  };
  const seen = [];
  const see = (what, ok, more = "") => {
    seen.push({ what, ok: Boolean(ok) });
    const extra = more === "" ? "" : `  (${typeof more === "string" ? more : JSON.stringify(more)})`;
    console.log(`${ok ? "ok" : "NOT OK"}  ${what}${extra.slice(0, 400)}`);
    return Boolean(ok);
  };
  /** a command inside the container (scripts/proof/box.ts) */
  const box = async (sh) => {
    const r = await fetch(BOX, { method: "POST", headers: { "x-box": WORD, "content-type": "application/json" }, body: JSON.stringify({ sh }) });
    if (!r.ok) throw new Error(`the helper in the container: HTTP ${r.status}`);
    return r.json();
  };
  const sh = async (c) => (await box(c)).out.trimEnd();
  /** a file's text, or null when it is not there */
  const file = async (path) => {
    const r = await box(`cat -- '${path}'`);
    return r.code ? null : r.out;
  };
  /** a folder with nothing in it but these files */
  const folder = async (path, files = {}) => {
    await sh(`mkdir -p ${HOME}/.old '${path}' && mv '${path}' "${HOME}/.old/$(date +%s%N)" && mkdir -p '${path}'`);
    for (const [n, text] of Object.entries(files)) await sh(`printf %s ${q(text)} > '${path}/${n}'`);
    return path;
  };
  /** wait until something is so; what it was in the end */
  const until = async (look, ms = 90_000, every = 250) => {
    for (const end = Date.now() + ms; ; await sleep(every)) {
      const v = await look();
      if (v || Date.now() > end) return v;
    }
  };

  const chat = (p = page) => {
    const text = () => p.locator("main, body").last().innerText();
    const stopButton = p.getByRole("button", { name: /^(Stop the turn|Stop)$/ });
    const c = {
      page: p,
      /** New chat in a folder, on an engine picked in the composer as a person does it */
      async begin(cwd, engine = "thClaws") {
        await go(`/new?cwd=${cwd}`, p);
        const pick = p.getByLabel("Engine", { exact: true }).first();
        await pick.waitFor({ timeout: 20_000 });
        if (!(await pick.innerText()).includes(engine)) {
          await pick.click();
          await p.getByRole("option", { name: new RegExp(`^${engine}`) }).click();
          await p.waitForFunction((e) => document.querySelector('[aria-label="Engine"]')?.textContent?.includes(e), engine);
        }
      },
      async say(what) {
        const t = p.locator("textarea").last();
        await t.click();
        await t.fill(what);
        await p.keyboard.press("Enter");
      },
      /** the running turn has ended */
      async over(ms = 150_000) {
        await stopButton.first().waitFor({ timeout: 8000 }).catch(() => {});
        await stopButton.first().waitFor({ state: "detached", timeout: ms });
        await sleep(400);
      },
      /** say it, wait for the end, and read the answer (the page loads the talk once more behind a first message) */
      async ask(what, ms) {
        await c.say(what);
        await c.over(ms);
        return until(c.answer, 8000);
      },
      /** to the end of the turn, saying yes to every card that comes: a model may look once more at what it got */
      async allowAll(ms = 150_000) {
        const allow = p.getByRole("button", { name: "Allow", exact: true }).last();
        await until(async () => {
          if (await allow.isVisible()) await allow.click().catch(() => {});
          return !(await c.busy());
        }, ms);
        await c.over();
      },
      stop: () => stopButton.first().click(),
      busy: () => stopButton.first().isVisible(),
      /** the session in the address */
      id: () => p.url().match(/\/s\/([0-9a-f-]{36})/)?.[1],
      /** the words of the last answer on the page */
      answer: async () => (await p.locator(".md:not(.md-user)").last().innerText().catch(() => "")).trim(),
      text,
      /** the open permission card; its whole input as the page shows it */
      async card(ms = 120_000) {
        const allow = p.getByRole("button", { name: "Allow", exact: true }).last();
        const got = await Promise.race([allow.waitFor({ timeout: ms }).then(() => true, () => false), c.over(ms).then(() => null, () => false)]);
        if (!got) return null;
        const box = allow.locator("xpath=ancestor::div[contains(@class,'rounded-xl')][1]");
        const shown = await box.locator("pre").innerText();
        return { box, tool: (await box.locator("span.font-semibold").first().innerText()).trim(), shown, input: JSON.parse(shown), allow, always: box.getByRole("button", { name: /^Always allow/ }), deny: box.getByRole("button", { name: "Deny" }) };
      },
    };
    return c;
  };

  return {
    see, go, box, sh, file, folder, until, chat, api, page,
    done() {
      const bad = seen.filter((s) => !s.ok);
      writeFileSync(resolve(outDir, `${name}.json`), JSON.stringify({ name, seen }, null, 2));
      console.log(`${name}: ${seen.length - bad.length} of ${seen.length} as they should be`);
      if (bad.length) throw new Error(`${name}: ${bad.map((b) => b.what).join("; ")}`);
    },
  };
};
export const q = (s) => `'${String(s).replaceAll("'", "'\\''")}'`;
/** the last call of a session's transcript route, as text to look into */
export const flat = (messages) => JSON.stringify(messages);
