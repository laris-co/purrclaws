// #16: opens every page, English and Thai, and prints what a person could still read of the app this one was forked from,
// and any button or field wider than its box. LOOK, SIZE and SCHEME as in shot.mjs; a picture of each page goes to the out folder.
const PAGES = ["/", "/chats", "/sessions", "/new", "/new?cwd=/home/purr/hello", "/bots", "/newbot", "/team", "/office", "/herdr", "/rooms", "/tasks", "/workspaces", "/data", "/proof", "/plugins", "/pair", "/awaken?name=Mali"];
const SECTIONS = ["engines", "plugins", "people", "account", "import", "browser", "kept", "hidden"].map((s) => `/settings?s=${s}`);
// file and folder names, commands and variables keep the old name on purpose
const FINE = /\.purrbot(-bots|-users)?\b|config\/purrbot|cache\/purrbot|purrbot (pair|plugins|command)|คำสั่ง purrbot|PURRBOT_\w+|CLAUDE\.md/g;
export default async ({ page, open, shot, api }) => {
  await open("/", 800);
  const all = await api("/api/sessions"); // an error object on a server that has no such route yet
  const chats = (Array.isArray(all) ? all : []).slice(0, 2).map((s) => `/s/${s.sessionId}`);
  let found = 0;
  for (const lang of ["en", "th"]) {
    await page.evaluate((l) => localStorage.setItem("purrbot-lang", l), lang);
    for (const p of [...PAGES, ...SECTIONS, ...chats, ...chats.slice(0, 1).map((c) => `${c}?view=terminal`)]) {
      await page.evaluate((h) => ((location.hash = `#${h}`), location.reload()), p);
      await page.waitForTimeout(1300);
      const { text, wide } = await page.evaluate(() => {
        const attrs = [...document.querySelectorAll("[title],[aria-label],[placeholder]")].flatMap((e) => ["title", "aria-label", "placeholder"].map((a) => e.getAttribute(a) ?? ""));
        const wide = [...document.querySelectorAll("button,a,label,h1,h2,h3,input")]
          .filter((e) => e.getBoundingClientRect().width > 0 && e.getBoundingClientRect().right > innerWidth + 1 && !e.closest("nav,[class*=overflow-x],aside"))
          .map((e) => (e.textContent || e.getAttribute("aria-label") || e.tagName).trim().slice(0, 40));
        return { text: [document.title, document.body.innerText, ...attrs].join("\n"), wide };
      });
      const bad = [...new Set(text.split("\n").filter((l) => /claude|purrbot|anthropic|\bSDK\b|maw token/i.test(l.replace(FINE, ""))))];
      for (const l of bad) console.log(`${lang} ${p}: ${l.trim().slice(0, 160)}`);
      for (const w of wide) console.log(`${lang} ${p}: past the right edge: ${w}`);
      found += bad.length + wide.length;
      await shot(`${lang}${p.replace(/[^a-z0-9]+/gi, "-").slice(0, 40)}`);
    }
  }
  console.log(found ? `${found} found` : "nothing found");
};
