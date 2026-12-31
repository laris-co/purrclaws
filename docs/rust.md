# The Rust backend

The server in `crates/server` answers the same routes as the Bun one in `server/`, with the same JSON, for the same web page
and the same files on disk. Since 30 December 2026 it is what the image runs. The Bun code stays the specification: what it
answered is recorded, and [`contract/parity.md`](contract/parity.md) says how the two compare.

```
crates/
  engine/        what an engine is: a Turn goes in, Events come out, an Approver says yes or no. No engine in it, but a
                 scripted one for tests (PURRCLAWS_FAKE_ENGINE=1)
  thclaws-sdk/   thClaws as a library: turns run inside the server, no process per turn
  omp-sdk/       omp through its own TypeScript SDK: one long-lived host, a typed client for it
  herdr-sdk/     herdr through its socket
  server/        the server: `purrclaws`
```

## Three things to know

1. **Every request passes one shell** (`http/shell.rs`): who is this, does it fit the route's schema, may they, does the
   page that asks belong to us, then the handler, then the person's filter, the log and the audit line. A handler gets a
   checked request and takes it with `Q` (query), `B` (body), `P` (path), `SessionId` and `Who`.
2. **The schemas are the Bun server's own.** `docs/contract/schemas.json` is written out of its running app
   (`scripts/contract/schemas.ts`); `http/schema.rs` checks against it and answers a 422 with the same words. A new route
   needs a row there and one in the role table (`http/roles.rs`); a route without a rule is for admins only.
3. **A route that is not ported answers 501**, an unknown one 404. So a page that misses something says what.

## Tests

`cargo test --workspace`. Everybody runs it all day, several at once, on machines that stand still for seconds. So:

- **Wait for the thing, not for a time.** `purrclaws::testing` has `until`, `until_so` and `ends`; the sdk crates have the
  same few lines in their tests, `test/wait.ts` is for bun. They give up after 30 s, when something is broken. Sleeping and
  then looking is fine only to say that something did *not* happen.
- A limit that is tested itself: make it an argument (`Patience`, `Spec::warm`) and put a wide gap between "in time" and "too
  late". "At once" is the quickest of some tries: a busy machine only makes some of them slower.
- A limit on somebody who answers in milliseconds (herdr, an engine's list, another machine) goes through
  `app.settings.limit(…)`: as written in real life, eight times as long in a test.
- **A port is 0, a folder is a `tempdir`, variables go into `app.env`**, and what a test starts, it ends. A fixture ends by
  itself when nobody reads it any more.
- After you wrote a test, break the code it is about and see it fail.
- The server's tests over HTTP are parts of one program, `crates/server/tests/all/` (a program each took longer to link than
  to run): `cargo test -p purrclaws --test all rooms::`. A new file goes in there with a line in `main.rs`. Only one that
  needs the process for itself is a file beside the folder (`turn_memory.rs`, `term_flood.rs`: they measure its memory).
- `bun scripts/steady.ts` runs all of it 20 times beside busy loops and lists what failed, what is slow and what was left
  running. Run it after a change to anything that waits.

## The debug log and its call tree

`app.log.add("kind", session, json!({…}))` writes a line the page's bug button shows, at once. The kind's first word is its
filter there (`turn.start`, `herdr.move`). The log masks what looks like a secret (`core/debug.rs`: names of fields, shapes of
keys, and every value given to `app.log.hide`), but write names and sizes, not values.

Every request is a span. Work worth a line of its own under it: `app.log.traced("listSpaces()", json!({}), work).await`,
`tried` when it can fail, `traced_now` when it does not wait. What it calls nests by itself; a new task or a blocking thread
takes its place in the tree along: `let here = debug::here();`, then `here.within(work)` or `here.enter(|| …)`.

## Sessions

- **What is a session here**: a transcript in `~/.purrbot/projects/<folder>/<session>.jsonl` (every turn is written there,
  whatever its engine), or a talk an engine keeps itself (`Engine::sessions`, `Engine::history`: started in a terminal).
  A session both know is listed and shown from our transcript. **Claude Code's own `~/.claude` is not read**: no engine here
  could continue those sessions.
- **The list** (`sessions/index.rs`) is in memory. Ask it, never the disk: `index::list` (all), `list_dir` (one folder, read
  now), `get` (one session, read now), `by_prefix`. The watcher (`sessions/watch.rs`) reads a written transcript again and
  tells `sessions.changed`; when the watch ends it looks every 5 s and tries again every minute. Without it
  (`PURRBOT_WATCH=0`) a list older than 30 s is read again behind its answer.
  `sessions-list.json` in the data folder is only for a fast start and may be deleted.
- **The messages** (`sessions/history.rs`): the ETag is the transcript's size and time. Of a transcript over 64 MB the
  newest 16 MB are read, so its first messages are missing on the page.
  What was read is kept (8 talks) and every answer is written out of it. One read at a time per session, and it goes on when
  the asker leaves: the lock goes into `spawn_blocking` with it. Do the same wherever a request starts slow work under a lock.
- **Lines** are read with `sessions::from_line`, not `serde_json` alone: Bun wrote texts cut in the middle of an emoji, and
  serde_json refuses the whole line then.
- **Names and tags** (`sessions/names.rs`) are lines at the end of the transcript; for a talk only its engine keeps, they
  are in `session-names.json`.
- **The end of a talk** (`sessions/tail.rs`, `GET /api/sessions/:id/tail`) has a time for every message and reads only the end
  of the file: `purrclaws peek`, `active` and `talk --wait` live on it. While a pane works, it is the engine's own file.
- To see it with made-up sessions, or with thousands: `scripts/proof/make-sessions.ts`, `scripts/proof/measure-sessions.ts`.

## A session between its messages

A session sleeps between two messages unless somebody sets it to **long run**: then its own engine runs it in a herdr pane
(`thclaws --cli --resume <id>`, `omp --resume <id>`), the same session, no copy.

- **One writer.** `sessions/writer.rs::of` says who writes a session now: a chat turn, a terminal, a pane, or nobody. Ask it
  before anything writes. While a session is on its way into a pane it is held with `Claim::quiet`, as a turn holds it.
  Waking and putting to sleep wait for each other (`live::hold`): hold it until the choice in `keep.json` is written, too.
- **Waking** (`sessions/live.rs::wake`) types one line into a pane. No secret is in it: the line names a named pipe of
  this user, and the server writes the folder's variables and a ticket for the model ("The model key" below) into it for the
  first reader, once (`core/handover.rs`).
  The folder's permission goes along as a flag, always: without it thClaws and omp run every command unasked.
- **The keeper** (`sessions/keeper.rs`) looks every 30 s and wakes long runs again after a restart of herdr, the server or the
  machine: a minute after herdr came up, in their old pane when herdr brought it back, three times in 15 minutes at most. A
  pane that was closed while herdr kept running is a person's decision: that session stays asleep. An omp that herdr brought
  back by itself has no key and no permission flag, so it is closed and opened properly. `PURRBOT_KEEPER=0` switches it off;
  `keep.json` holds the choices. Its rules are tested with a played herdr and clock (`World`).
- **Questions.** `herdr/ask_menu.rs` reads the question a pane waits at off its screen, `herdr/ask_answer.rs` presses the
  answer: every step is seen on the screen before the next one, and nothing is sent that the pane does not show. The screens
  they were written for are in `test/fixtures/ask-menu`; a new version of thClaws or omp that draws differently shows no
  question rather than a wrong one. Record its screen there first.
- **Messages to a live session** are typed into its pane, never into a question, and for thClaws never while it works: it
  would read them as the answer to its next question. One message at a time, without control characters: use
  `live::type_into`, which does all of this.
- **What was said in a pane** is added to our transcript when the agent there pauses or its pane closes
  (`sessions/catch_up.rs`), so the chat page shows it.
- **Health** (`sessions/health.rs`) says why a session does not answer, each check with the line it was decided on. Z.ai's
  error codes and what they mean here are in its tests.

## The command line

`bin/purrbot.ts` is TypeScript and knows nothing but the HTTP API (through `sdk/`). `purrclaws <anything but serve>` becomes it
(`command.rs`), so one name does both. It takes that file from the image's launcher, `PURRCLAWS_ROOT` or the
checkout it was built in, never from the folder it is called in, and bun reads no `bunfig.toml` or `.env` there. Its tests run it as a child: against a stand-in (`test/bin/stand-in.ts`), and in
`test/bin/real.test.ts` against the built server with the scripted engine: `cargo build -p purrclaws && bun test test/bin`.
`PURR_SERVER=<program>` names another server.

Every bun test at once is `PURR_SERVER=target/debug/purrclaws bun test`, after that build; CI runs it on each push. On
Linux it wants `direnv`, and `bwrap` with `socat` for the tests of users' turns. What is not there is skipped: the server
above, and `mosquitto` with `mosquitto_sub` for two tests of the mqtt plugin (Debian has the broker in `/usr/sbin`). The
contract's tests make homes under `~/.cache`, whose path must be short (`CONTRACT_TMP` names another folder).

## Plugins

A plugin is a folder with a `plugin.json` and a TypeScript program (`plugins/README.md`); `host/manager.rs` runs each one that
is on with `bun`, found on the PATH, and talks to it in JSON lines. Without bun the plugin says so in Settings > Plugins.
An engine plugin brings an agent that speaks ACP: while the plugin runs, `engines/acp.rs` is in the list of engines under
its id. An engine plugin may not be named like an engine that is built in, so `plugins/thclaws`, which the Bun server
needs, is no plugin here. Plugins, their agents and maw plugins start without the server's model keys (`env::clean`): one that
needs a key names a `pass` entry in its settings. The tests of the plugin host start real plugins, so they need bun too.

## Nothing outlives the server

A server that is told to stop ends its programs itself. One that is killed (`kill -9`, out of memory) cannot, so it starts a
second, very small process of its own program, the guard (`crates/guard`), and tells it which process groups it started.
When the pipe to the guard closes, whatever the reason, the guard ends what is left: first it waits a second, then asks, then
kills. On Linux that is the group, its session and everything they started; on macOS the group. Not found: a program that
put itself in a session of its own and whose parent had already ended (a real daemon). Let alone on purpose: herdr's
server with its panes, also when the `herdr` that started it in a terminal here is still running.
`crates/server/tests/leftovers.rs` kills a server while a turn, a shell command, a terminal, a plugin that floods its output,
an ACP agent that spins and omp's host with a command run, and looks in `/proc` for what is left.

Three more limits of the same kind: an ACP agent that talks faster than its turn is read waits (8 MB at most are held);
a plugin's secret printed in two pieces of a streamed answer is cut out too; omp's host goes after 5 minutes without work
(`PURRBOT_WARM_MS`), and a turn that does not end after Stop no longer keeps its session busy.

## herdr

herdr (the terminal manager) is optional. Where it is missing, every route about it answers with empty lists and a `note` that
says so. `herdr/panes.rs` says which talk is live in which pane, `herdr/map.rs` (`everyone`) every agent and space of this
machine, thClaws too, which herdr itself does not know.

- **Its program is started where the socket cannot do it**: `Home::ensure` (a session whose server is down),
  `herdr/machines.rs` (other machines, over ssh; never one that is switched off in `herdr machine list`), the Terminal view's
  `herdr agent attach` (`herdr/terminal_order.rs`) and a WezTerm window on a Mac (`herdr/wezterm.rs`). Everything else goes
  over its socket.
- **A member is woken** (`herdr/team_control.rs`) by typing `Engine::terminal`'s command into a new pane, on its newest talk. Its
  program gets a ticket for the model through a pipe that is read once (`core/handover.rs`), so neither the key nor the ticket is
  in a command line or a log ("The model key", below).
- **One at a time**: whatever opens or closes a member's pane holds its folder (`team_control::Hands`), and its talk is claimed
  (`Claim::quiet`) until the program shows itself. A pane we opened is remembered
  (`panes::is_restored`), so it is never taken for one that herdr brought back without its ticket.
- **Processes** (`herdr/procs.rs`) come from the crate `sysinfo`: no `ps`, no `lsof`.
- To see it: `scripts/proof/make-herdr.sh` makes panes and a team inside the app's container.

## Which key a turn runs on

`core/env.rs` decides it. `env::for_turn(&app, &cwd, &Auth::parse(…))` gives the variables of the folder's `.envrc` (through
direnv, only when it is allowed), and apart from them the turn's own GLM key when there is one: `ZAI_API_KEY` in that
`.envrc`, or a provider from Settings on Z.ai whose key is in `pass`. No key of its own means the server's. `TurnEnv::give`
puts both into the engine's `Turn` and refuses (409) when that engine cannot run on another key (`Engine::takes_key`: thClaws
and omp can). A model key is never in `Turn::env`: the commands an agent runs could print it. GET /api/auth offers only what an engine here takes, so
Claude logins from team files are not in it.

`ZAI_BASE_URL` in the server's own environment sends thClaws' calls, and the key with them, to another address: an `https://` one,
or `http://` on this computer. Anything else is left out, with a line in the server's output. omp does not read it: its calls
go to Z.ai, unless `PURRCLAWS_OMP_BASE_URL` names another address, under the same rule. A `baseUrl` in omp's `models.yml` moves
nothing: that file is where a command of an agent can write, and the key goes where the address says. The proof log says for each
turn where it went.

## The hub

`hub.rs` and `hub/`: a bot's checkouts as a tree, a line to its sessions (`send`), and a report from all its worktrees
(`start_sync`). It reaches sessions only through the trait `Hands` (`hub/hands.rs`), so a new way to write into a session goes
there, and the tests play every session themselves (`hub/tests.rs`). Lines to one session wait for each other and for a turn
that runs, at most 15 minutes. `hub/git.rs` reads a checkout with gix: `git::state` gives what `git status --porcelain` counts.

## The fence: data, commands, passes

In the container a command of an agent is the same user as the server ([security.md](security.md#inside-the-container) says what
keeps them apart). For code that means:

- **A file of ours** is `app.settings.data("x.json")`: a `DenPath`, which only `core::files` opens (`read_json`, `write_json`, `open`,
  `append_line`, …, and `.list()`). `std::fs` does not take one; for several steps at once: `den::inside(|| …)` with `.path()`,
  never over an await. On your computer both work, in the container only the first, so do not get around the type.
- **A file that a program we start has to reach** is `app.settings.open("x")`. Every command can read and change it: trust
  nothing in it.
- **A path somebody else wrote** (a team file, a bot.json, a request) is a plain `Path`, and is opened as anybody would.
- **A program that holds something of ours** is started with `den::private(|| command.spawn())`.
- **A program that has to ask us something** gets a pass: `pass::issue(app, Kind::…, || Bearer { … })`, its token in `PURRBOT_TOKEN`,
  and you keep the `Held` for as long as the program lives. A new route for passes goes into the list in `http/pass.rs`, and
  its handler asks `who.pass` what is the asker's own.
- `Settings::for_test` has no fence; `tests/all/fence.rs` says `fenced = true` for the HTTP side. What the kernel does is tried in the
  container: `scripts/proof/fence.sh`.

## The model key

**The key stays in this server.** thClaws runs inside it and calls Z.ai with the key itself. Every other program that calls the
model (omp's host, the engines' own screens in a terminal or a herdr pane) asks this server on loopback, with a ticket where
its key would be:

```
POST /api/model/zai/v1/messages            ->  https://api.z.ai/api/anthropic/v1/messages
POST /api/model/zai/chat/completions       ->  https://api.z.ai/api/coding/paas/v4/chat/completions
POST /api/model/thclaws/chat/completions   ->  the same, or ZAI_BASE_URL of this server
```

- **The route** (`http/model.rs`) puts the key in the ticket's place and passes the call on; the answer comes back piece by
  piece, with Z.ai's status and `Retry-After`. Nothing else is there: no other path, method or host, no redirect is followed,
  and it answers programs on this computer only, never a page. It stands beside the shell, because no person asks there. When
  the asker goes, the call to Z.ai ends. 32 MB at most for a request; the key is cut out of whatever comes back.
- **A ticket** (`engines/tickets.rs`, `pbm_…`) opens these two routes and nothing else, and ends with what it was made for: the
  host, the turn, the terminal, the program in the pane. It stands for one key: the server's, read at each call, or a folder's
  or provider's own. A call that runs when its ticket ends stops, and does not look like a whole answer.
- **A pane outlives the server.** Its ticket is kept in `model-tickets.json` as a hash, with the place of the pane, so the next
  server knows it again; the ticket itself is written nowhere. It is good while the program it was given to is in that pane
  (herdr says so, looked at every 10 s), also when the pane moves.
- **How the programs are told**: thClaws reads `ZAI_BASE_URL`. omp has no variable for it: its host is told by the server, its
  own screen by a small extension of ours (`crates/omp-sdk/host/screen.ts`).
- **omp's web search does not ask Z.ai.** Its chain (omp 19.9.0) starts at Parallel and goes on to other services that need no
  key; `web/zai` is not in it, also when the model names it. So no ticket goes there, and the search works: what is searched
  for is sent to those services (`scripts/proof/omp-search.ts`). One of them, Exa, always fails in a chat (`Settings not
  initialized`: the host starts no global settings of omp), and the chain goes on to the next.
- **What a command of an agent can still do**: ask the model with the ticket it finds in the environment of a screen it runs
  in, for as long as that is open. `scripts/proof/key-hunt.sh` looks for the key as such a command.
- **What it costs**: 0.2 ms until the first byte, 0.4 ms on a whole answer (`--example model-route`; Z.ai's own first byte takes
  0.8 to 3.7 s). Every debug line `model.call` says for whom a call was, how it ended and how long it took.

**How the key gets here.** In the container the entrypoint reads it as root and gives it to the server on standard input
(`PURRCLAWS_GLM_KEY_FILE=-`): it is in no file the agents' user can open, and `docker compose restart` takes a changed one.
Whatever runs at that start is the image's own: `~/.local/bin`, which an agent can write and which outlives a restart, goes on
the `PATH` only after the server was found there, and `curl` reads no `~/.curlrc`. A program left there under the server's name
was handed the key before that (`image.yml` now plants one). On
Linux the server also closes `/proc/<its pid>` (memory, variables, open files) to other programs of the same user. Without
the container the key's file belongs to you, and so do the commands you allow: whoever may read your files may read it. There
too, the key can come from a password store and never be in a file: `pass show glm | PURRCLAWS_GLM_KEY_FILE=- purrclaws`. A
key in a folder's `.envrc`, or in `pass` for a provider, is where you put it: the server hands it to nobody, but a command
may open the same file.

A folder or a provider may bring the only key there is: `engines::pick_for` lets an engine pass that lacks nothing else.

**The keys of other model services** (`engines::services`, [models.md](models.md)) come in behind it, a line each: `<address>
<key>`, from the files in `secrets/keys`. A file is named by the address its key belongs to, and the key is looked up by the
address a row in Settings has: so whoever changes a row cannot send a key to another place. The turn gets the address, the way
the service talks and the key as one thing (`purr_engine::Service`), so the engine knows no service by itself, and one that cannot
talk that way is refused before anything is sent (`Engine::speaks`). Without the container the files lie in
`secrets/keys` and are closed to thClaws' shell like the GLM key's.

## Who gets in

`http/identity.rs` decides it for every request, in this order: an API token or a sign-in cookie (that person), a pass (what a
program we started may do), the pairing token (admin), this computer (admin; behind the fence only with the owner's token), a
tailnet login that `tailscale serve` names (its owner is admin, anybody else waits for
approval), a public sign-in route, else the sign-in page or a 401. What a header is worth is decided in `http/pair.rs`:

- **This computer** is a connection from loopback that was asked by a loopback name (`localhost`, `127.0.0.1`), without any
  sign of a proxy. A page on another site that points its own name at 127.0.0.1 (DNS rebinding) is a stranger.
- **`Tailscale-User-Login`** counts only on a request that also came by a tailnet name (`Host` ends in `.ts.net`): `tailscale
  serve` answers under no other, and a page that points its own name here may send any header but not that Host. A tailnet
  with a domain of its own (Headscale) pairs or signs in instead.
- **What a proxy says** (`Tailscale-User-Login`, `X-Forwarded-For`, `Cf-Connecting-Ip`) counts only on a connection from where
  our proxies are: loopback (not behind the fence), and in a container its gateway, because `tailscale serve` of the host comes in there.
  `PURRCLAWS_PROXIES` (a comma list of addresses, or `none`) says it otherwise. Publish the container's port on 127.0.0.1
  only: Docker Desktop shows every visitor as the gateway. A container on the host's own network (`--network host`, macvlan)
  has the router of the house as its gateway: set `PURRCLAWS_PROXIES=none` there.
- **A wrong key is a 401**, from this computer too. It never falls through to the next way in.

People, their hashes and passkeys are in `users.json`, sign-in cookies in `user-sessions.json`, both 0600 and both as the Bun
server writes them. `http/users.rs` says at its top what ends what. A `users.json` that cannot be read lets nobody in and is never
written over. A connection that stays open asks `users::still_in` now and then (`GET /api/events` does): a block counts there
too, and so does a sign-out or a new password — a `tokio::sync::watch` wakes every open stream of that cookie. A check that
takes a while (a password) is good for the person as they were: `users::start_session` and `set_password` take that `User` and
look again, so a reset in the meantime wins.

- **Cookies**: the sign-in cookie and the cookie of a sign-in under way are `__Host-purrbot_user` / `__Host-purrbot_signin`
  (Secure, Path=/, no Domain) over HTTPS, so another machine of the same tailnet or domain cannot plant one the server will
  read. Over plain loopback they keep the plain names, where Safari drops a Secure cookie. `purrbot_pair` is one name
  everywhere. The hash of the credential is kept on `Who.key`, so what stays open ends with it.
- **The browser** (`http/browser.rs`): a state-changing call must come from our own page (Origin + `Sec-Fetch-*`); a form
  content type (`multipart`, `x-www-form-urlencoded`, `text/plain`) cannot stand in for a JSON call (415); every page carries
  a CSP with `frame-ancestors 'none'`, the sign-in pages with a per-request nonce. So a cross-site fetch, a form in
  a message, a cross-origin WebSocket, framing and DNS rebinding are all refused.
- **Limits** (`http/crowd.rs`): a body is read only to a cap by role (413), a body with too many JSON values is refused before
  it is expanded (413), a person's daily uploads are capped (429), and the audit lines that can be made without end are
  capped per name and overall (`http/audit.rs`).

The whole picture — what the server trusts, what each role may do, and what is **not** protected — is in `docs/security.md`,
with the attack table in `docs/proof/13-attack-web/`.

**In the container** (`Settings::container`: the image sets `PURRCLAWS_CONTAINER=1`; an address of `0.0.0.0` alone does not
count) no browser is "this computer": the browser at the published port arrives from the gateway and pairs with the link
that the start prints. What only the computer itself may do elsewhere (a new pairing token, the address for phones) it may
do too, when it is an admin's and came by a loopback name without a proxy (`pair::is_at_the_computer`). Such a browser also
gets its cookies without `Secure`, or Safari would drop them. The server cannot see the computer's `tailscale`, so somebody
gives the address on **Pair a phone** (`pair-base` in the data folder) or in `PURRBOT_PAIR_BASE`. `tests/container.rs`
holds what the compose install relies on.

Tests: `tests/people.rs` (who gets in, and the attacks), `tests/passkeys.rs` (answers that the Bun server's library took, one
per kind of key; `bun crates/server/tests/fixtures/passkeys.ts` makes new ones), `tests/signin.rs` (sign-in plugins, tailscaled),
`tests/attacks.rs` (attacks from outside over real HTTP; `scripts/proof/attacks.mjs` does them again in a browser).

## Programs that embed thClaws

thClaws runs shell commands in a kernel sandbox (Landlock) by starting the program it lives in again, with `__confine` as
the first argument. `main` must call `thclaws_sdk::maybe_handle_confine_subcommand()` before anything else. Without it every
shell command would start a second server.

## A chat turn

`chat::turn::start(app, order, who)` is the one way to run a turn: the page, the CLI, rooms, tasks and the hub all end there
(`turn::ask` waits for the words). What it does, in order:

1. **Refuses early**, before any stream: no prompt, no such folder, an engine that is not here or not ready (409), a session
   somebody else writes (409 with `writer`), a second chat of the same person (429).
2. **Picks the engine**: the session's own, always; else the turn's, the team member's, the folder's, Settings', thClaws. A
   session never moves to another engine: asking for one is a 409.
3. **Runs it in a task of its own**, from the first check on. Leaving the page only detaches the reader. A reader that takes nothing for 30 s is let
   go too, so nothing heaps up in memory. Stop (`POST /api/turn/stop`) or the server's own end cancels it.
4. **Writes the transcript** as it goes (`sessions/transcripts.rs` has the format): `~/.purrbot/projects/<folder>/<session>.jsonl`,
   one line per message, whatever the engine. A talk that began in a terminal is copied in when it goes on here.

Who may run a tool is decided in `chat/approver.rs`, never by an engine: the turn's mode, "always allow" of this session, the
folder's choice as it is at that moment, and else a card in the page (15 minutes without an answer is a no).
"Accept edits" covers files inside the folder; not `.git`, `.envrc` or an engine's own settings, which make programs run.

**A person with role user** gets walls (`chat/fence.rs`): a folder of their own inside the bot's, no shell, no network, no
environment of this server; what writes needs an admin's yes, or "accept edits" for all people in Settings. Files that steer
an engine or git are refused in every mode. An admin's turn in such a folder runs in the same walls. Only engines that keep a
`purr_engine::Fence` may run it (thClaws, omp).

## The terminal

`GET /api/term` is a WebSocket with a program behind it (`herdr/terminals.rs` runs it, `herdr/terminal_order.rs` says what
runs): the session's engine in its own terminal, a new session in a folder, or a herdr pane attached. For admins and pages of
ours only.

- One watcher at a time; the last one who opens it has it. The program goes on without one for `orphanSeconds`, and its
  last 512 KB are drawn again for whoever comes back.
- A program waits for a watcher that reads slowly, as in any terminal. One that takes nothing for 5 s is dropped.
- Whoever is blocked, or is no admin any more, is put out of an open terminal within a second (close 4003).
- A session its engine does not have is refused (404): both programs would start another, empty one.
- One writer: a chat turn refuses a session with a terminal and the other way round. When a terminal ends, what was said in
  it is written into our transcript (`sessions/catch_up.rs`, as for a pane), and until then the session still counts as written.
- The program asks before it runs something, as the folder's permission says (`--permission-mode`, `--approval-mode`).
- It gets a ticket, not the GLM key: it asks the model through this server ("The model key" below, and the top of
  `terminal_order.rs`).

## Teams

A team comes from a team file, an OpenBot import, a charter (`PURRBOT_CHARTER`, read at every start) or by hand
(`workspaces/`). `gix` does the git work: "Add a member" makes a commit on a branch of its own straight from the objects, so
the charter's checkout is never touched, no hook runs, no commit is signed and nothing is pushed. Folder trust: neither thClaws nor omp asks "trust
this folder?" in a terminal, so the button never types into a pane.

Reading a charter again (`imports.rs`; `charter/README.md` has the rules for people): a team is known by its file, else by its
name, else by who is in it, and its workspace keeps its id. Ask `store::charter_team`, not the team's name: the file may have
another one since. Members are matched by their name in the charter, then by folder, then by id. Ids are ASCII and unique, so two
members with Thai names are `gang` and `gang-2`: never make one from a name again. `store::is_home` says that a folder is
somebody's own; a new chat in it is not lifted to a git repository's root.

A home that cannot be written does not stop an import: it is a line in `changes`. A change of one bot answers 400 with "saved,
but ...": the change is kept.

The first start copies a charter that is no repository to `~/charter`. The copy is made in `.purrclaws-part` inside that folder
and moves up when it is whole, so a server stopped half way finishes on its next start. Two servers that start at once wait for
each other at the folder `charter.lock` in the data folder (the Bun server takes the same one). Whatever somebody else wrote (a team
file, a `bot.json`) is read with `files::read_small`: a plain file of a sane size, never a pipe. Every change of a workspace
holds `Teams::one_writer`.

## Linux and macOS

Everything is meant to run on both; `cfg!(target_os = "macos")` is for the few places where the system differs:

| | Linux | macOS |
|---|---|---|
| thClaws' shell | Landlock, through `__confine` | Seatbelt, `/usr/bin/sandbox-exec`; `thclaws-sdk/src/shell.rs` adds that a closed file, or a folder above it, is not moved or cloned, and that `open` and Apple events start nothing outside the sandbox |
| what other programs were started with | `/proc` is closed to commands | open: Seatbelt has no rule for it. The key is never in our environment |
| `ps` in a command | starts, but has no `/proc` to read | is setuid, does not start |
| tailscaled's local API | its socket | the socket, or the app from tailscale.com on its port (`http/tailnet.rs`). The App Store's app keeps its password to itself: set `PURRBOT_TAILNET_USERS` and `PURRBOT_PAIR_BASE` |
| transcripts | inotify | FSEvents |
| open files | 1024 at the start, or more | 256; `files::enough_open_files` asks for 10240 on both |
| file names | as written | `AGENTS.md` = `agents.md` = `agentſ.md`: compare names as `chat/fence.rs` does |
| a socket's path | 107 bytes | 103, and `$TMPDIR` alone takes about 57: tests use `tempdir::Dir`, which goes to `/tmp` then |

CI runs the tests on Linux only. So after a change to one of these, or now and then, run them on a Mac, with Rust, bun and
the command line tools of Xcode:

```bash
cargo test --workspace
cargo test -p purrclaws --test sandbox        # what a command of the model can reach, asked through the server
```

What only fails to compile on a Mac is found on Linux, in CI's job `macos-compiles` and by hand:

```bash
rustup target add aarch64-apple-darwin
export CC_aarch64_apple_darwin=true CXX_aarch64_apple_darwin=true AR_aarch64_apple_darwin=true
cargo clippy --workspace --all-targets --target aarch64-apple-darwin -- -D warnings
```

Checking makes no program, so the C in some crates (`ring`) needs no compiler for a Mac: `true` stands in for it.

## Working on it

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
PURRBOT_DATA_DIR=/tmp/purr PURRCLAWS_FAKE_ENGINE=1 cargo run -p purrclaws      # http://127.0.0.1:4747, a scripted engine
```

The page comes from `dist/` (`bun install && bun --bun vite build`); the README's "Without a container" has the rest.
