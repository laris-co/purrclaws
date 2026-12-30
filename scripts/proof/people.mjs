// #6: who may come in. The sign-in page a stranger gets, Settings > People, and a passkey made and used for real: the
// browser's own virtual device answers WebAuthn, so the page, the browser and the server do the whole round.
// People here are made up. A visitor from another computer is this browser with the header a proxy adds.
export default async ({ page, context, shot, api }) => {
  const base = "http://localhost:4747"; // passkeys need a name, not a number
  const visitor = () => context.setExtraHTTPHeaders({ "x-forwarded-for": "198.51.100.9" });
  const invite = async (login, name, role) => (await api("/api/users/invite", { method: "POST", body: { login, name, role } })).link.split("?invite=")[1];
  const ok = (what, is) => {
    console.log(`${is ? "ok" : "NOT OK"}  ${what}`);
    if (!is) throw new Error(what);
  };

  // this computer invites two people; a third one waits (anybody left from another run goes first)
  for (const u of await api("/api/users")) await api(`/api/users/${u.id}`, { method: "DELETE" });
  const ada = await invite("ada", "Ada", "admin");
  const mai = await invite("mai", "Mai", "user");
  const noi = await page.request.get(`${base}/api/me`, { headers: { "x-forwarded-for": "198.51.100.7", "tailscale-user-login": "noi@example.com", host: "box.example.ts.net" } });
  ok("a tailnet login nobody knows waits for approval", (await noi.json()).status === "pending");

  // Ada opens her link and sets a password
  await visitor();
  await page.goto(`${base}/?invite=${ada}`);
  await page.fill("input[name=password]", "a made-up password");
  await page.fill("input[name=again]", "a made-up password");
  await Promise.all([page.waitForURL(`${base}/`), page.click("button")]);
  // a visitor (x-forwarded-for, so "remote") gets the __Host- cookie: Secure, Path=/, no Domain, so a neighbour on another
  // loopback port cannot plant one (tests/attacks.rs::a_neighbour_cannot_put_its_own_sign_in_into_a_browser)
  ok("an invite link signs in", (await context.cookies(base)).some((c) => c.name === "__Host-purrbot_user" && c.httpOnly && c.secure));
  await page.goto(`${base}/#/settings?s=people`);
  await page.waitForTimeout(1500);
  await shot("people");

  // Mai, on a phone
  await context.clearCookies();
  await page.goto(`${base}/?invite=${mai}`);
  await page.fill("input[name=password]", "another made-up one");
  await page.fill("input[name=again]", "another made-up one");
  await Promise.all([page.waitForURL(`${base}/`), page.click("button")]);

  // a stranger: a wrong password, in words
  await context.clearCookies();
  await page.goto(base);
  await page.fill("input[name=login]", "mai");
  await page.fill("input[name=password]", "a guess");
  await page.click("text=Sign in >> nth=1");
  await page.waitForSelector("#e:has-text('wrong name or password')");
  await shot("sign-in");

  // Mai signs in with her password and adds a passkey
  await page.fill("input[name=password]", "another made-up one");
  await Promise.all([page.waitForNavigation(), page.keyboard.press("Enter")]);
  const cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  const { authenticatorId } = await cdp.send("WebAuthn.addVirtualAuthenticator", { options: { protocol: "ctap2", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
  const account = async () => {
    await page.goto(base);
    await page.click("text=Mai"); // a person with role user has a page of their own: their chats, and this
    await page.waitForSelector("text=Add a passkey");
  };
  await account();
  await page.click("text=Add a passkey");
  await page.waitForSelector("text=Passkey added");
  const { credentials } = await cdp.send("WebAuthn.getCredentials", { authenticatorId });
  ok(`the device holds a passkey for ${credentials[0]?.rpId}`, credentials.length === 1 && credentials[0].isResidentCredential);

  // her chats, nobody else's (made-up ones: scripts/proof/make-sessions.ts, two of them with "owner": "mai" in origins.json)
  await page.goto(`${base}/#/`);
  await page.waitForTimeout(1200);
  const hers = await (await page.request.get(`${base}/api/sessions`)).json();
  ok(`Mai's list holds ${hers.length} chats, all hers`, hers.length > 0 && hers.every((x) => x.owner === "mai"));
  await page.getByText(hers[0].summary).first().click();
  await page.waitForTimeout(1500);
  await shot("only-her-chats");

  // signs out, and in with the passkey alone
  await page.request.fetch(`${base}/api/auth/logout`, { method: "POST" });
  await context.clearCookies();
  await page.goto(base);
  await Promise.all([page.waitForNavigation(), page.click("#pk")]);
  const me = await (await page.request.get(`${base}/api/me`)).json();
  ok(`signed in with the passkey: ${me.login}, role ${me.role}, last used ${Boolean(me.passkeys[0]?.lastUsed)}`, me.login === "mai" && me.passkeys[0].lastUsed);
  await account();
  await shot("passkey");

};
