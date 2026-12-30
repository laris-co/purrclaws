// Proof pictures for pull requests: drive the running app in a real browser and save what it shows.
//   node shot.mjs <scenario.mjs> [out dir]
// A scenario exports default async ({ page, shot, open, say, turn, base }) => { ... }. scripts/proof/run.sh starts this in
// Playwright's container inside the app container's own network, so the page is "this computer" for the server and no port
// is opened for it.
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { chromium } from "playwright";

const [, , scenario, outDir = "out"] = process.argv;
const base = process.env.BASE ?? "http://127.0.0.1:4747";
const look = process.env.LOOK ?? "";
const [width, height] = (process.env.SIZE ?? "1360x860").split("x").map(Number);
mkdirSync(outDir, { recursive: true });

const browser = await chromium.launch();
const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 2, locale: "en-US", colorScheme: process.env.SCHEME ?? "light" });
const page = await context.newPage();
const problems = [];
page.on("pageerror", (e) => problems.push(`page error: ${e.message}`));
page.on("response", (r) => {
  const u = new URL(r.url());
  if (r.status() >= 500) problems.push(`${r.status()} ${r.request().method()} ${u.pathname}`);
});

const open = async (hash = "", wait = 900) => {
  await page.goto(`${base}/${look ? `?look=${look}` : ""}${hash ? `#${hash}` : ""}`, { waitUntil: "load" });
  await page.waitForTimeout(wait);
};
const shot = async (name, opts = {}) => {
  const path = resolve(outDir, `${name}.png`);
  await page.screenshot({ path, ...opts });
  console.log(`shot ${name}.png  ${page.url().replace(base, "")}`);
};
// type into the chat box and send
const say = async (text) => {
  const box = page.locator("textarea").last();
  await box.click();
  await box.fill(text);
  await page.keyboard.press("Enter");
};
const idle = async (ms = 120_000) => {
  // a running turn shows a Stop button; it is over when that is gone
  await page.waitForSelector('[aria-label="Stop the turn"]', { timeout: 15_000 }).catch(() => {});
  await page.waitForSelector('[aria-label="Stop the turn"]', { state: "detached", timeout: ms });
  await page.waitForTimeout(700);
};
const api = async (path, init) => {
  const r = await page.request.fetch(`${base}${path}`, { ...(init?.body ? { data: init.body } : {}), method: init?.method ?? "GET" });
  const t = await r.text();
  try {
    return JSON.parse(t);
  } catch {
    return t;
  }
};

const run = (await import(resolve(scenario))).default;
// signed in once: the cookie stays with this browser
if (process.env.PAIR) await page.goto(`${base}/?pair=${process.env.PAIR}`, { waitUntil: "load" });
let failed = null;
try {
  await run({ page, context, open, shot, say, idle, api, base, outDir });
} catch (e) {
  failed = e;
  await shot("failed").catch(() => {});
}
for (const p of [...new Set(problems)]) console.log(`! ${p}`);
await browser.close();
if (failed) {
  console.error(failed.stack ?? String(failed));
  process.exit(1);
}
