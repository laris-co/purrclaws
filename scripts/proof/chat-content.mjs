// #48, chat 5: what goes in and what comes out: a picture, a long paste, Thai, a code block, a tool with a very long output.
import { HOME, kit, sleep } from "./chat-kit.mjs";

const ENGINES = process.env.ENGINE ? [process.env.ENGINE] : ["thClaws", "omp"];

export default async (all) => {
  const k = await kit(all, "chat-content");
  const { see, page } = k;
  // a picture, made here: a red square with a word in it
  const paint = await all.context.newPage();
  await paint.setViewportSize({ width: 320, height: 200 });
  await paint.setContent(`<body style="margin:0;background:#c22;color:#fff;font:700 64px sans-serif;display:grid;place-items:center;height:100vh">MANGO</body>`);
  const png = await paint.screenshot();
  await paint.close();

  for (const [n, engine] of ENGINES.entries()) {
    console.log(`— ${engine}`);
    const dir = await k.folder(`${HOME}/content-${engine.toLowerCase()}`);
    const c = k.chat();
    await c.begin(dir, engine);

    // Thai and a code block
    const thai = await c.ask("ตอบเป็นภาษาไทยหนึ่งประโยค: แมวไทยพันธุ์วิเชียรมาศมีตาสีอะไร แล้วเขียนฟังก์ชัน Python สองบรรทัดชื่อ meow ที่พิมพ์คำว่า เหมียว ใน code block");
    see(`${engine}: Thai in, Thai out`, /[ก-๙]{6,}/.test(thai) && /ฟ้า|น้ำเงิน|blue/i.test(thai), thai.replace(/\s+/g, " "));
    const code = page.locator(".md:not(.md-user) pre code").last();
    see(`${engine}: the code is a code block, with its lines`, (await code.innerText().catch(() => "")).trim().split("\n").length === 2 && (await code.innerText()).includes("def meow"), await code.innerText().catch(() => "none"));
    const id = c.id();

    // a picture
    await page.locator("input[type=file]").first().setInputFiles({ name: "sign.png", mimeType: "image/png", buffer: png });
    await page.getByLabel(/^Remove sign\.png/).waitFor({ timeout: 15_000 });
    const sees = await c.ask("Which word is on this picture, and what colour is behind it? If you cannot see it, say: I cannot see pictures.");
    see(`${engine}: the model sees the picture`, /mango/i.test(sees) && /red/i.test(sees), sees.replace(/\s+/g, " "));
    await k.go(`/s/${id}`);
    await page.getByText(/Which word is on this picture/).first().waitFor({ timeout: 15_000 });
    await sleep(800);
    const drawn = await page.locator("img[src^='data:image/png']").evaluateAll((all) => all.filter((i) => i.naturalWidth === 640 && i.getBoundingClientRect().width > 100).length);
    see(`${engine}: the picture is in the talk after a reload`, drawn === 1, `${drawn} drawn`);
    see(`${engine}: and the page stands at the end of the talk`, await page.locator(".md:not(.md-user)").last().evaluate((e) => e.getBoundingClientRect().bottom < innerHeight && e.getBoundingClientRect().top > 0));
    if (n === 0) await all.shot("picture");

    // a long paste, typed as one block: 60,000 letters, the word is near the end
    const lines = Array.from({ length: 900 }, (_, i) => `${i + 1}. The keeper of shelf ${i + 1} writes down what the cats did there in the night.`);
    lines[871] = "872. Here the keeper wrote only one word: rhubarb.";
    await page.evaluate((t) => navigator.clipboard?.writeText?.(t).catch(() => {}), "x").catch(() => {});
    const box = page.locator("textarea").last();
    await box.click();
    await box.evaluate((e, t) => {
      const d = new DataTransfer();
      d.setData("text/plain", t);
      e.dispatchEvent(new ClipboardEvent("paste", { clipboardData: d, bubbles: true, cancelable: true }));
      document.execCommand("insertText", false, t);
    }, `${lines.join("\n")}\n\nOn which shelf did the keeper write only one word, and which word? Short.`);
    await page.keyboard.press("Enter");
    await c.over();
    const paste = await c.answer();
    see(`${engine}: a paste of ${lines.join("\n").length} letters is read to its end`, /872/.test(paste) && /rhubarb/i.test(paste), paste);
    const fits = await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth);
    see(`${engine}: and the page holds it`, fits);

    // a tool with a very long output (2.3 MB)
    await c.say("Run exactly this command with your shell tool, as it is, without a pipe: seq 1 330000. I want its whole output in the chat. Then tell me the last number it printed, nothing else.");
    const card = await c.card();
    if (!card) throw new Error(`no card: ${await c.answer()}`);
    await card.allow.click();
    const at = Date.now();
    await c.allowAll();
    const last = await c.answer();
    see(`${engine}: a very long output is cut for the model, and it still answers`, /330[, ]?000/.test(last), last);
    const body = JSON.stringify(await k.api(`/api/sessions/${id}`)).length;
    await k.go(`/s/${id}`);
    const t = Date.now();
    await page.getByText(/seq 1 330000/).first().waitFor({ timeout: 30_000 });
    see(`${engine}: the talk opens quickly with it`, Date.now() - t < 5000, `${Date.now() - t} ms, ${Math.round(body / 1024)} KB of history, the turn took ${((t - at) / 1000).toFixed(0)} s`);
    await page.getByRole("button", { name: /seq 1 330000/ }).first().click();
    await sleep(600);
    if (n === 0) await all.shot("long-output");
  }
  k.done();
};
