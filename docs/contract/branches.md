# Branches of the Bun server's routes that no recorded question runs

Written by `bun scripts/contract/branches.ts`: do not edit it. Line numbers are those of the day it was written.
Counted: every function, `if`, `else`, both sides of `? :`, `case` and `catch` in `server/routes`. Not counted: an `if`
without `else` that never was false, and `&&`, `||`, `??`. A branch that is listed was never asked for, so nothing
says that the Rust server does the same there.

**194 of 781 branches have no case** (587 run).

## server/routes/brain.ts: 3 of 27

- 27 (? yes): `const ws = b.workspace ? getWorkspace(b.workspace) : null;`
- 28 (function): `return { name: b.name || folder.split("/").pop() || "bot", title: b.title, folder, model: b.model, …`
- 28 (function): `return { name: b.name || folder.split("/").pop() || "bot", title: b.title, folder, model: b.model, …`

## server/routes/chat.ts: 2 of 22

- 73 (: no): `const tr = body.turn ? purr.turnAsk.get(body.turn) : undefined;`
- 172 (function): `async ({ purr }) => await runProof(purr.port),`

## server/routes/config.ts: 7 of 38

- 86 (? yes): `...(m && engine ? { member: { workspace: m.workspace, bot: m.bot.id, name: m.bot.name, engine, mode…`
- 105 (: no): `return (Array.isArray(v) ? v : []).slice(0, 200).flatMap((m) => {`
- 111 (if): `if (!(e instanceof PluginError)) throw e;`
- 112 (: no): `const code = e.status === 404 ? 404 : e.status === 409 ? 409 : e.status === 504 ? 504 : 502;`
- 112 (? yes): `const code = e.status === 404 ? 404 : e.status === 409 ? 409 : e.status === 504 ? 504 : 502;`
- 112 (: no): `const code = e.status === 404 ? 404 : e.status === 409 ? 409 : e.status === 504 ? 504 : 502;`
- 128 (catch): `} catch (e) {`

## server/routes/events.ts: 8 of 26

- 25 (? yes): `return ids.length ? { ...e, ids } : null;`
- 29 (case): `case "agents.changed":`
- 33 (? yes): `return owns(who, e.id) ? e : null;`
- 52 (function): `let stop = () => {};`
- 58 (catch): `} catch {`
- 67 (function): `const beat = setInterval(() => write(': ping\n\n'), HEARTBEAT_MS);`
- 76 (catch): `} catch {}`
- 79 (function): `cancel() {`

## server/routes/herdr.ts: 6 of 29

- 68 (: no): `const repo = repoOf(query.cwd ?? (sid ? await purr.cwdOfSession(sid) : undefined));`
- 121 (function): `const cwd = live.find((a) => a.sessionId === m.sessionId)?.cwd ?? "";`
- 122 (? yes): `const hit = botForPath(cwd, body.workspace && body.workspace !== "local" ? body.workspace : undefin…`
- 122 (: no): `const hit = botForPath(cwd, body.workspace && body.workspace !== "local" ? body.workspace : undefin…`
- 123 (if): `if (!hit) continue;`
- 127 (catch): `} catch (e) {`

## server/routes/mcp.ts: 13 of 55

- 38 (catch): `} catch {`
- 47 (if): `if (!r.ok) return text('HTTP ${r.status}', true);`
- 52 (if): `if (!d.ok) continue;`
- 62 (if): `if (!r.ok) return text('HTTP ${r.status}: ${await r.text()}', true);`
- 64 (: no): `return json(rows.map((x) => ({ id: x.sessionId, title: x.summary, folder: x.cwd, changed: new Date(…`
- 75 (: no): `const t = (m.blocks ?? []).map((b) => (b.type === "text" ? b.text : b.type === "tool_use" ? '[tool …`
- 75 (? yes): `const t = (m.blocks ?? []).map((b) => (b.type === "text" ? b.text : b.type === "tool_use" ? '[tool …`
- 75 (: no): `const t = (m.blocks ?? []).map((b) => (b.type === "text" ? b.text : b.type === "tool_use" ? '[tool …`
- 76 (: no): `return t ? '${m.role ?? m.type}: ${t}' : "";`
- 106 (if): `if (!line) continue;`
- 113 (if): `else if (e.type === "approval") asks.push({ id: e.id, tool: e.tool, input: e.input });`
- 114 (if): `else if (e.type === "error") return text('the turn failed: ${e.message}', true);`
- 118 (if): `if (!stop.signal.aborted) return text('the turn failed: ${(e as Error).message}', true);`

## server/routes/orchestra.ts: 5 of 33

- 95 (? yes): `? { pane: rt.pane, hsession: rt.hsession && /^[\w.-]+$/.test(rt.hsession) ? rt.hsession : undefined…`
- 95 (? yes): `? { pane: rt.pane, hsession: rt.hsession && /^[\w.-]+$/.test(rt.hsession) ? rt.hsession : undefined…`
- 95 (: no): `? { pane: rt.pane, hsession: rt.hsession && /^[\w.-]+$/.test(rt.hsession) ? rt.hsession : undefined…`
- 165 (? yes): `return s ? { ok: true, waiting: s.reports.filter((r) => r.at === null).length, delivered: s.deliver…`
- 165 (function): `return s ? { ok: true, waiting: s.reports.filter((r) => r.at === null).length, delivered: s.deliver…`

## server/routes/plugins.ts: 1 of 26

- 21 (: no): `throw e instanceof PluginError ? new Fail(e.status, e.message) : e;`

## server/routes/sessions.ts: 75 of 153

- 126 (: no): `if (!r.ok) return r.status === 409 ? status(409, { error: r.error }) : status(502, { error: r.error…`
- 137 (function): `const live = herdrAgents(true).find((a) => a.sessionId === params.id);`
- 160 (? yes): `if (!r.ok) return r.status === 403 ? status(403, { error: r.error }) : r.status === 404 ? status(40…`
- 160 (: no): `if (!r.ok) return r.status === 403 ? status(403, { error: r.error }) : r.status === 404 ? status(40…`
- 162 (? yes): `setKeep(id, { sleep: "longrun", cwd, hsession: r.hsession, pane: r.pane, state: r.summoned === "alr…`
- 162 (: no): `setKeep(id, { sleep: "longrun", cwd, hsession: r.hsession, pane: r.pane, state: r.summoned === "alr…`
- 162 (? yes): `setKeep(id, { sleep: "longrun", cwd, hsession: r.hsession, pane: r.pane, state: r.summoned === "alr…`
- 162 (: no): `setKeep(id, { sleep: "longrun", cwd, hsession: r.hsession, pane: r.pane, state: r.summoned === "alr…`
- 184 (? yes): `const tSession = b.target?.startsWith('${here}:') ? b.target.slice(here.length + 1) : b.hsession;`
- 189 (if): `if (tSession) b.hsession = tSession;`
- 193 (if): `if (theirs) return status(403, { error: theirs });`
- 196 (if): `if (info.tag) await tagSession(r.sessionId, info.tag).catch(() => {});`
- 196 (function): `if (info.tag) await tagSession(r.sessionId, info.tag).catch(() => {});`
- 199 (function): `const repo = info.cwd.split("/").find((x) => x.endsWith("-oracle"));`
- 200 (function): `const near = herdrAgents(true).find((a) => a.cwd && repo && a.cwd.includes(repo));`
- 201 (if): `if (b.hsession && !running.includes(b.hsession)) return status(409, { error: 'herdr session "${b.hs…`
- 203 (if): `if (!hs) return status(409, { error: "no herdr session is running" });`
- 204 (? yes): `const skip = purr.folderSkips(info.cwd) ? " --dangerously-skip-permissions" : "";`
- 204 (: no): `const skip = purr.folderSkips(info.cwd) ? " --dangerously-skip-permissions" : "";`
- 206 (if): `if (b.show !== false) showInWezterm(hs, ran.workspace);`
- 209 (catch): `} catch (e) {`
- 231 (: no): `const r = await forkSession(id, { ...(info.cwd ? { dir: info.cwd } : {}), ...(b.title ? { title: b.…`
- 231 (: no): `const r = await forkSession(id, { ...(info.cwd ? { dir: info.cwd } : {}), ...(b.title ? { title: b.…`
- 233 (function): `if (info.tag) await tagSession(r.sessionId, info.tag).catch((e) => dlog("session.fork.tag-failed", …`
- 237 (catch): `} catch (e) {`
- 250 (if): `if (purr.sessionWriter(id)) return status(409, { error: "this session is running somewhere; file it…`
- 267 (if): `if (!r.ok) return r.status === 409 ? status(409, { error: r.error }) : status(500, { error: r.error…`
- 267 (? yes): `if (!r.ok) return r.status === 409 ? status(409, { error: r.error }) : status(500, { error: r.error…`
- 267 (: no): `if (!r.ok) return r.status === 409 ? status(409, { error: r.error }) : status(500, { error: r.error…`
- 268 (if): `if (keepOf(id)?.sleep === "longrun") setKeep(id, null);`
- 270 (: no): `return r.released === "free" ? { ...rest, note: "no herdr pane holds this session" } : rest;`
- 301 (: no): `if (!r.ok) return r.status === 404 ? status(404, { error: r.error }) : r.status === 409 ? status(40…`
- 302 (? yes): `setKeep(id, { sleep: "longrun", cwd, hsession: r.hsession, pane: r.pane, state: r.summoned === "alr…`
- 302 (: no): `setKeep(id, { sleep: "longrun", cwd, hsession: r.hsession, pane: r.pane, state: r.summoned === "alr…`
- 306 (if): `if (herdrAgents(true).some((a) => a.sessionId === id) || purr.wakingIn(id)) {`
- 306 (function): `if (herdrAgents(true).some((a) => a.sessionId === id) || purr.wakingIn(id)) {`
- 308 (if): `if (!r.ok) return r.status === 409 ? status(409, { error: r.error }) : status(500, { error: r.error…`
- 308 (? yes): `if (!r.ok) return r.status === 409 ? status(409, { error: r.error }) : status(500, { error: r.error…`
- 308 (: no): `if (!r.ok) return r.status === 409 ? status(409, { error: r.error }) : status(500, { error: r.error…`
- 320 (function): `const live = (await herdrAgentsAsync()).find((a) => a.sessionId === id);`
- 321 (if): `if (live) {`
- 323 (function): `const rt = setTimeout(() => rp.kill(), 4000);`
- 326 (function): `const all = rout.replace(/\x1b\[[0-9;?]*[A-Za-z]/g, "").split("\n").map((l) => l.replace(/\s+$/, ""…`
- 328 (function): `const rules = all.map((l, i) => (/^[─━]{20,}/.test(l.trim()) ? i : -1)).filter((i) => i >= 0);`
- 328 (? yes): `const rules = all.map((l, i) => (/^[─━]{20,}/.test(l.trim()) ? i : -1)).filter((i) => i >= 0);`
- 328 (: no): `const rules = all.map((l, i) => (/^[─━]{20,}/.test(l.trim()) ? i : -1)).filter((i) => i >= 0);`
- 328 (function): `const rules = all.map((l, i) => (/^[─━]{20,}/.test(l.trim()) ? i : -1)).filter((i) => i >= 0);`
- 329 (? yes): `const tail = (rules.length ? all.slice(rules.at(-1)! + 1) : all.slice(-6)).filter((l) => l.trim());`
- 329 (: no): `const tail = (rules.length ? all.slice(rules.at(-1)! + 1) : all.slice(-6)).filter((l) => l.trim());`
- 329 (function): `const tail = (rules.length ? all.slice(rules.at(-1)! + 1) : all.slice(-6)).filter((l) => l.trim());`
- 344 (function): `const live = (await herdrAgentsAsync()).find((a) => a.sessionId === id) ?? null;`
- 345 (? yes): `const screen = live ? await paneScreen(live.hsession, live.pane) : null;`
- 367 (? yes): `...(live ? { pane: live.pane, hsession: live.hsession, status: live.status } : {}),`
- 368 (? yes): `...(screen !== null && n > 0 ? { screen: screenTail(screen, n) } : {}),`
- 381 (? yes): `return at ? { pane: at.pane, hsession: at.hsession, ask: at.menu } : { ask: null };`
- 395 (if): `if (answering.has(id)) return status(409, { error: "another answer to this menu is on its way" });`
- 402 (if): `if (body.cancel) {`
- 410 (function): `return { did, label: picks.map((n) => at.menu.options[n - 1]!.label).join(", "), pane: at.pane };`
- 411 (catch): `} catch (e) {`
- 412 (if): `if (e instanceof AskRefused) return status(e.status, { error: e.message });`
- 424 (function): `async function paneScreen(hsession: string, pane: string): Promise<string | null> {`
- 426 (function): `const rt = setTimeout(() => rp.kill(), 4000);`
- 429 (? yes): `return (await rp.exited) === 0 ? bareScreen(out) : null;`
- 429 (: no): `return (await rp.exited) === 0 ? bareScreen(out) : null;`
- 434 (function): `const live = (await herdrAgentsAsync()).find((a) => a.sessionId === id);`
- 435 (? yes): `const screen = live ? await paneScreen(live.hsession, live.pane) : null;`
- 436 (? yes): `const menu = live && screen !== null ? askAt(live.status, screen) : null;`
- 437 (? yes): `return live && menu ? { pane: live.pane, hsession: live.hsession, menu } : null;`
- 441 (function): `function keyboard(hsession: string, pane: string): AskPane {`
- 442 (function): `const tell = async (...args: string[]) => {`
- 444 (function): `const t = setTimeout(() => p.kill(), 4000);`
- 447 (if): `if (code !== 0) throw new AskRefused(409, "herdr did not reach the pane");`
- 450 (function): `screen: async () => (await paneScreen(hsession, pane)) ?? "",`
- 451 (function): `press: (keys) => tell("send-keys", pane, ...keys),`
- 452 (function): `type: (words) => tell("send-text", pane, words),`

## server/routes/signin.ts: 34 of 81

- 43 (if): `for (const [k, v] of flows) if (v.until < now) flows.delete(k);`
- 44 (if): `if ([...flows.values()].filter((v) => v.from === f.from).length >= PER_ADDRESS) return false;`
- 44 (function): `if ([...flows.values()].filter((v) => v.from === f.from).length >= PER_ADDRESS) return false;`
- 45 (if): `if (flows.size >= 1000) flows.delete(flows.keys().next().value!); // and all of them together canno…`
- 60 (? yes): `const typed = viaCloudflare(req) ? req.headers.get("x-original-host") : null;`
- 62 (: no): `if (!isRemote(req, ip)) return host === 'localhost:${port}' || host === '127.0.0.1:${port}' ? 'http…`
- 65 (: no): `return forced ? forced + callbackPath(plugin) : null;`
- 70 (: no): `return [...new Set([wayBack(req, ip, port, plugin), served ? served + callbackPath(plugin) : null, …`
- 73 (: no): `const stopWords = (e: string) => (e === "access_denied" ? "You stopped the sign-in." : /^[a-z_]{1,4…`
- 73 (? yes): `const stopWords = (e: string) => (e === "access_denied" ? "You stopped the sign-in." : /^[a-z_]{1,4…`
- 73 (: no): `const stopWords = (e: string) => (e === "access_denied" ? "You stopped the sign-in." : /^[a-z_]{1,4…`
- 76 (function): `function identityOf(v: unknown, provider: string): Identity | null {`
- 78 (? yes): `const subject = typeof o.subject === "string" ? o.subject.trim() : "";`
- 78 (: no): `const subject = typeof o.subject === "string" ? o.subject.trim() : "";`
- 79 (? yes): `const email = typeof o.email === "string" ? o.email.trim().toLowerCase() : "";`
- 79 (: no): `const email = typeof o.email === "string" ? o.email.trim().toLowerCase() : "";`
- 80 (if): `if (!subject || subject.length > 200 || o.emailVerified !== true || !EMAIL.test(email)) return null;`
- 81 (? yes): `return { provider, subject, email, name: typeof o.name === "string" ? o.name.slice(0, 80) : undefin…`
- 81 (: no): `return { provider, subject, email, name: typeof o.name === "string" ? o.name.slice(0, 80) : undefin…`
- 109 (? yes): `from: (envMode() ? "env" : isSigninMode(c.signin?.mode) ? "config" : "default") as "env" | "config"…`
- 130 (function): `if ([...flows.values()].filter((v) => v.from === from && v.until > Date.now()).length >= PER_ADDRES…`
- 131 (if): `return page(429, "Try later", '<p>Too many sign-ins were started from here. Try again in a few minu…`
- 135 (if): `if (!redirectUri) return page(400, "Open purrbot at its address", '<p>${esc(p.label)} works at this…`
- 141 (: no): `to = typeof r?.redirect === "string" ? r.redirect : "";`
- 142 (catch): `} catch (e) {`
- 145 (if): `if (!/^https:\/\/[^\s]+$/.test(to)) return page(502, "Sign-in failed", '<p>${esc(p.id)} gave no htt…`
- 147 (if): `return page(429, "Try later", '<p>Too many sign-ins were started from here. Try again in a few minu…`
- 169 (if): `if (!open("signin")) return answer(page(403, "Sign-in is off", '<p>${esc(closed("signin"))}.</p>${b…`
- 171 (if): `if (!plugin?.signin) return answer(page(404, "No such sign-in", back));`
- 175 (catch): `} catch (e) {`
- 179 (if): `if (!id) return answer(page(502, "Sign-in failed", '<p>${esc(plugin.name)} did not say who you are:…`
- 181 (if): `if ("error" in r) return answer(page(r.status, "Not signed in", '<p>${esc(r.error)}</p>${back}'), i…`
- 183 (if): `if (u.status === "blocked") return answer(page(403, "Not allowed", '<p>${esc(u.login)} may not use …`
- 185 (if): `return answer(page(403, "Waiting for approval", '<p>Hello <b>${esc(u.login)}</b>. The admin of this…`

## server/routes/system.ts: 2 of 27

- 50 (? yes): `gateway: process.env.ANTHROPIC_BASE_URL ? new URL(process.env.ANTHROPIC_BASE_URL).host : null,`
- 88 (: no): `return { link, qr: link ? pairQrSvg(link) : null, port, here: !isRemote(request, ipOf(server, reque…`

## server/routes/team.ts: 20 of 99

- 149 (function): `const w = herdrWaiting().find((a) => a.cwd && (a.cwd === b.cwd || a.cwd.startsWith('${b.cwd}/')));`
- 152 (if): `if (!/trust this folder/i.test(read)) return status(409, { error: 'pane ${w.pane} is waiting, but n…`
- 206 (function): `const a = here.find((x) => x.cwd && (x.cwd === m.cwd || x.cwd.split("/").pop() === m.cwd.split("/")…`
- 207 (if): `if (a) return { name: m.name, awake: true, pane: a.pane, status: a.status, herdr: a.hsession };`
- 209 (? yes): `return { name: m.name, awake: pids.length > 0, pids, status: pids.length ? 'running outside herdr (…`
- 233 (? yes): `const okName = (x?: string) => (x && /^[\w./@-]{1,120}$/.test(x) ? x : undefined);`
- 235 (? yes): `const ws = { id: "__local__", name: "local", bots: [{ id: "m", name: m.name, cwd: m.cwd, session: m…`
- 272 (if): `if (/\.(zip|gz|tgz|7z|rar)$/i.test(f) || head.includes(0)) {`
- 281 (if): `if (!team) return status(404, { error: checkTeamFile(root, ws.teams[0]?.name).lines.map((l) => '${l…`
- 281 (function): `if (!team) return status(404, { error: checkTeamFile(root, ws.teams[0]?.name).lines.map((l) => '${l…`
- 292 (catch): `} catch (e) {`
- 319 (if): `if (!team) return status(400, { error: 'team ${ws.teams[0]?.name} not in ${ws.source.path}' });`
- 321 (if): `if (bad) return status(400, { error: bad });`
- 349 (: no): `const ws = r.workspace ? getWorkspace(String(r.workspace)) : null;`
- 355 (catch): `} catch (e) {`
- 412 (: no): `const onIt = mc.label === "local" ? !want || want === purr.machine : want && mc.host.toLowerCase().…`
- 414 (function): `const a = mc.agents.find((x) => x.cwd.split("/").pop() === m.name);`
- 415 (if): `if (a) {`
- 416 (? yes): `m.live = { machine: mc.label, pane: a.pane, status: a.status, session: a.session ?? null, herdrSess…`
- 416 (: no): `m.live = { machine: mc.label, pane: a.pane, status: a.status, session: a.session ?? null, herdrSess…`

## server/routes/users.ts: 18 of 111

- 107 (if): `if (u.hostname === "localhost" && u.port === String(port)) return { rp: "localhost", origin: u.orig…`
- 108 (catch): `} catch {}`
- 116 (if): `for (const [k, x] of challenges) if (x.until < Date.now()) challenges.delete(k);`
- 179 (if): `if (!party) return status(400, { error: "passkeys work on this purrbot's https address (tailscale s…`
- 191 (if): `if (!open("passkey")) return status(403, { error: closed("passkey") });`
- 207 (if): `if (!v.verified) return no;`
- 224 (: no): `return who ? me(who) : status(401, { error: "sign in first" });`
- 235 (function): `if (u.password && !(await Bun.password.verify(body.current ?? "", u.password).catch(() => false))) …`
- 242 (if): `if (body.revokeTokens) updateUsers((users) => void (users.find((x) => x.id === u.id)!.tokens = []));`
- 242 (function): `if (body.revokeTokens) updateUsers((users) => void (users.find((x) => x.id === u.id)!.tokens = []));`
- 242 (function): `if (body.revokeTokens) updateUsers((users) => void (users.find((x) => x.id === u.id)!.tokens = []));`
- 263 (catch): `} catch (e) {`
- 279 (: no): `return id ? publicUser(userById(id)!).passkeys : [];`
- 288 (if): `if (!party) return status(400, { error: "passkeys work on this purrbot's https address (tailscale s…`
- 321 (if): `if (!v.verified || !v.registrationInfo) throw new Error("not verified");`
- 326 (catch): `} catch (e) {`
- 390 (? yes): `const base = servedBase(purr.port) ?? (fromPage && !/\/\/(127\.|localhost)/.test(fromPage) ? fromPa…`
- 390 (: no): `const base = servedBase(purr.port) ?? (fromPage && !/\/\/(127\.|localhost)/.test(fromPage) ? fromPa…`
