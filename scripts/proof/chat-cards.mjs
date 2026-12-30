// #48, chats 1 and 2: a chat that asks before it writes, on each engine. The card shows the whole input; Deny with a reason
// writes nothing and the model knows the reason; asked again, Allow writes what the card said; Always allow is for this
// session and this tool only.   ENGINE=omp runs one of them.
import { HOME, kit } from "./chat-kit.mjs";

const ENGINES = process.env.ENGINE ? [process.env.ENGINE] : ["thClaws", "omp"];

export default async (all) => {
  const k = await kit(all, "chat-cards");
  const { see } = k;
  for (const engine of ENGINES) {
    console.log(`— ${engine}`);
    const dir = await k.folder(`${HOME}/cards-${engine.toLowerCase()}`, { "notes.txt": "Miso sleeps on the third shelf. She wakes at five.\n" });
    const c = k.chat();
    await c.begin(dir, engine);

    // it reads, then wants to write
    await c.say("Read notes.txt with your read tool. Then write sum.txt with your write tool: two short lines about it. If you are refused, do not try again: tell me the reason you were given, word by word.");
    let card = await c.card();
    see(`${engine}: it read the file and asks before it writes`, card && /read/i.test(await c.text()), card?.tool);
    const [waiting] = await k.api(`/api/approvals?session=${c.id()}`);
    see(`${engine}: the card shows the whole input`, JSON.stringify(waiting?.input) === JSON.stringify(card.input) && /sum\.txt/.test(card.shown) && (await card.box.locator("pre").evaluate((e) => e.scrollWidth <= e.clientWidth + 1)), card.shown.replace(/\s+/g, " "));
    await card.box.getByPlaceholder(/why not/i).fill("shelves are secret, says the librarian");
    if (engine === ENGINES[0]) await all.shot("card");
    await card.deny.click();
    await c.over();
    see(`${engine}: denied, and nothing is written`, (await k.file(`${dir}/sum.txt`)) === null);
    see(`${engine}: the model knows why`, /librarian/i.test(await c.answer()), await c.answer());

    // asked again
    await c.say("The librarian changed her mind. Write sum.txt now with your write tool.");
    card = await c.card();
    const text = card?.input.content ?? card?.input.file_text ?? "";
    await card.allow.click();
    await c.over();
    const written = await k.file(`${dir}/sum.txt`);
    see(`${engine}: allowed, and written as the card said`, written !== null && text.length > 0 && written.trim() === text.trim(), written);

    // always: this tool, this session
    await c.say("With your write tool write a.txt with the word one. When that is done write b.txt with the word two, in a second call.");
    card = await c.card();
    await card.always.click();
    const more = await c.card(); // null: the turn ended without another card
    see(`${engine}: Always allow, and the second file asks nothing`, more === null && (await k.file(`${dir}/a.txt`))?.trim() === "one" && (await k.file(`${dir}/b.txt`))?.trim() === "two");
    if (more) await more.deny.click().then(() => c.over());
    await c.say("Run the command `cp a.txt c.txt` with your shell tool. If you are refused, say so and stop.");
    card = await c.card();
    see(`${engine}: another tool still asks`, card && /cp a\.txt c\.txt/.test(card.shown), card?.tool);
    if (card) await card.deny.click();
    await c.over();
    see(`${engine}: that one denied did not run`, (await k.file(`${dir}/c.txt`)) === null);
    if (engine === ENGINES[0]) await all.shot("cards-after");

    // a new session asks again
    const first = c.id();
    await c.begin(dir, engine);
    await c.say("With your write tool write d.txt with the word four. If you are refused, say so and stop.");
    card = await c.card();
    see(`${engine}: a new chat in the same folder asks again`, card && c.id() !== first);
    if (card) await card.deny.click();
    await c.over();
    see(`${engine}: and it did not write`, (await k.file(`${dir}/d.txt`)) === null);
  }
  k.done();
};
