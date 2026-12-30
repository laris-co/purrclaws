// #48, chat 9: no key, and a key the service does not know. What the page says before anybody writes, and what a chat says:
// what is wrong, and how to mend it. Needs a server that was started like that, so scripts/proof/chats.sh starts two:
//   PART=nokey   no key file        PART=wrongkey   a file with a key that nobody has
import { HOME, kit } from "./chat-kit.mjs";

const PART = process.env.PART ?? "nokey";
// words that tell a person what to do: the file, the place the key comes from
const MENDS = /glm_key|z\.ai|PURRCLAWS_GLM_KEY/i;

export default async (all) => {
  const k = await kit(all, `chat-${PART}`);
  const { see, page } = k;
  const dir = await k.folder(`${HOME}/${PART}`);
  await k.go("/settings?s=engines");
  await page.waitForTimeout(1500);
  const settings = await page.locator("main, body").last().innerText();
  if (PART === "nokey") see("Settings says that the key is missing, and where it goes", /no key|not ready|missing/i.test(settings) && MENDS.test(settings), settings.split("\n").find((l) => /no key|missing/i.test(l)));
  await all.shot(`${PART}-settings`);
  for (const [n, engine] of ["thClaws", "omp"].entries()) {
    const c = k.chat();
    await c.begin(dir, engine);
    await c.say("Hello, are you there?");
    const bad = page.locator(".text-danger").filter({ hasText: /\w{4,}/ }).last();
    const said = await bad.waitFor({ timeout: 90_000 }).then(() => bad.innerText(), () => "");
    see(`${engine}: the chat says what is wrong, and how to mend it`, /key/i.test(said) && MENDS.test(said), said.replace(/\s+/g, " "));
    see(`${engine}: it does not go on as if it worked`, !(await c.busy()) && !/undefined|\[object|panicked|stack/i.test(said));
    see(`${engine}: no key is in the words`, !(await c.text()).includes("made-up-key-nobody-has"));
    if (n === 0) await all.shot(PART);
  }
  k.done();
};
