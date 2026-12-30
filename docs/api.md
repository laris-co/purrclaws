# purrbot API and CLI

The server listens on `http://127.0.0.1:4747` (loopback only). The command line (`bin/purrbot.ts`;
`purrclaws` in the container, `purrbot` everywhere) wraps the same API; `PURRBOT_URL` points it elsewhere. `maw purr` is the same CLI as a
maw plugin (`maw/README.md`).

## SDK (sdk/)

Programs call this API through the purr SDK, and the CLI and `maw purr` call it through nothing else:

```ts
import { Purr } from "./sdk"; // "purrbot/sdk" from a package that depends on this repo
const purr = new Purr(); // PURRBOT_URL, else http://127.0.0.1:4747
for await (const e of purr.turn({ prompt: "hi", cwd: "/path/to/repo" })) if (e.type === "delta") process.stdout.write(e.text);
```

A typed method for every route in the HTTP table below, turns and brain builds as NDJSON async iterators, the debug log
as Server-Sent Events, and one error type, `PurrError` (`http` with the server's own words, `unreachable`, `timeout`,
`aborted`). `sdk/README.md` lists the calls; `sdk/types.ts` has every request and answer.

## CLI

`purrbot help` prints every command, grouped, one line each, with examples; `purrbot help <command>` (or
`purrbot <command> --help`, `-h`) prints its usage, notes, flags and examples; `purrbot help --json` prints all of it
for scripts and agents. The list lives in `bin/cli/commands.ts`, and the argument parser reads the same list.

Outside commands work the way git's do (`bin/cli/outside.ts`): an executable named `purrbot-<name>` on PATH runs as
`purrbot <name> ...`, with every word after the name passed as typed and its exit code returned; `purrbot help <name>`
runs it with `--help`, and `purrbot help` lists them under "From PATH". purrbot's own commands always win. Oracle
Chat's CLI is one: `ln -s <oracle-chat>/bin/oc.ts ~/.local/bin/purrbot-oc`, then `purrbot oc ls`.

```
Chat & sessions   ask · talk · chat · sessions · locate · peek · active · online · agents · who · spaces · stale · stop · open
Bots & teams      ws · bots · add · send · hey · reply · tree · sync · report · move · file · brain · recall
Rooms & tasks     rooms · room · tasks · task
Wake & sleep      wake · sleep · keep · summon · release · skeletons
Machines & peers  herdr · discord · pair · users · signin
Data              data · timings
Server            engines · plugins · status (serve) · doctor · help · version
```

- `--ws` defaults to `purrbot ws use <id>` (stored in `~/.config/purrbot/cli.json`; `PURRBOT_CLI_CONFIG` moves that
  file), else `local`. `ws use` refuses a workspace the server does not have.
- `--json` prints raw JSON, for scripts and other agents: the list commands, `status`, `doctor`, `help`, `version`,
  `open`, and the one object of `ask` / `talk` described below.
- Flags are checked against the command: an unknown flag, a missing value or a number that is not one is a usage
  error (`purrbot: unknown flag --dyr for ask (did you mean --dry?)`), never ignored. A yes/no flag never takes the next
  word (`ask neo --json "hi"` keeps its message); `--` ends the flags.
- Exit codes: `0` ok, `1` runtime error (no server, refused, not found), `2` usage error. Errors go to stderr, with
  the next step on the line below; an empty list says so on stderr, so stdout stays clean.
- `ask` exits `3` when the turn ran and failed: no model key, a refusal or a limit of the model's API. `--json` has `ok: false`
  and `error`, the engine's own words. `1` is a turn that never began (refused, no server), or one that somebody stopped.
- Colour and symbols only on a terminal: `NO_COLOR=1` or `--no-color` turns them off, `FORCE_COLOR=1` on for a pipe.
  Tables are aligned by display width (Thai and wide characters included) and cut to the terminal's width.
- `sessions` prints local time (it printed UTC).

`doctor` says whether a message can be answered here, and only reads: the server answers, thClaws and omp are ready, there is
a model key (never its value, and it is not tried), the charter and its teams, herdr and the agents in it, the data folder, the
CLI's own config, the phone link, other servers on the tailnet. It exits 1 when a check fails; warnings do not.

No engine runs in the command line and no transcript is read by it: the server is asked for everything, so a server on
another machine (`PURRBOT_URL`) works the same. What a session said last comes from `GET /api/sessions/:id/tail`.

`discord --dry` prints the access rules and where the bot key would come from (whether that `pass` entry exists),
then stops: it never decrypts the key and never connects.

`active` lists every session written in the last N minutes (default 15), newest first: when, who writes it (a
herdr pane and its state, a chat turn, or nobody any more) and its newest line. `--watch` redraws every 5 s: run it in a herdr
pane as a live board. Empty sessions are hidden (`--all`). `--cols 3` draws block cards in 3 columns with shared borders (session,
folder, writer, then the newest events one per line: `->` tool, `<-` result, `SY` said, `U` prompt, `!!` why a turn failed); a card whose transcript
moved since the last redraw is marked `*` in amber. The grid is fluid: it fills the pane's width and height, re-measured on
every redraw, so fewer sessions give taller cards with more events (no TTY: `LINES` / `COLUMNS`).
`--tab` draws nothing itself: it opens a new herdr tab "active" in the current workspace, splits it into a grid
(`--cols`, default 3; at most `--max` panes, default 6) and runs `purrbot peek <session> --follow` in each pane, named
after the session's folder. Close the tab to stop them all.

`peek` prints the end of a session as a timeline in local time (read only): USER prompts, `->` tool calls, `<-` results, SAY
words, FAIL why a turn failed. The header gives now, the timezone and how long ago it was last written, so a stuck or finished
session is plain. A bot or folder peeks the session its live herdr pane holds, else its newest. `--follow` keeps printing new
lines.

`ask` and `talk` have three output modes:

| mode | stdout | stderr |
|---|---|---|
| normal | the reply, streamed | plan, session, timing, file |
| `--json` | one object when the turn ends | nothing (`--verbose` keeps it) |
| `--ndjson` | every server event as it streams (the old `ask --json`) | plan lines |

The `--json` object of an ad-hoc turn:

```json
{
  "ok": true, "mode": "adhoc",
  "target": { "ref": "siam", "kind": "workspace bot", "name": "Siam", "cwd": "/home/purr/team/siam", "machine": "purrclaws" },
  "how": "continue talk session", "session": "5159fa75-...", "engine": "thClaws 0.162.0", "model": null, "auth": null, "on": "this machine",
  "reply": "...", "subtype": "success", "turns": 1, "ms": 2745, "denied": [],
  "ran": { "engine": "thclaws", "dest": "api.z.ai", "model": "zai/glm-5.4", "creds": ["..."] },
  "file": "/home/purr/.purrbot/projects/.../5159fa75-....jsonl",
  "where": { "checked": { "machine": "purrclaws", "folder": "...", "worktree": "main checkout", "branch": "main" }, "reported": { "machine": "purrclaws", "session": "..." } },
  "dry": false
}
```

`where` is `null` unless the WHERE line was asked for (`--where`, or any oracle found through maw). `checked` is
measured by the CLI; `reported` is parsed from the AI's own WHERE line. A `talk` that went into an open herdr pane
prints `{ "ok": true, "mode": "live", "sent": true, "herdr": "...", "pane": "...", "session": "...", "replyTo": "..." }`.
Any failure prints `{ "ok": false, "error": "..." }` and exits 1; a usage error adds `"usage": true` and exits 2.
A turn that ran and failed prints the turn's object with `"ok": false, "error": "..."` and exits 3.

`steps` lists what happened under the hood, in order: `thinking` (its text, when the model shows it), `recall`, and
each `tool` with `name`, `input`, `ok`, `result` (first 2000 characters) and `ms`. `costUsd` is the turn's cost.

To watch it live instead: `--trace` prints, as they happen and timed from the send, `init` (session, model, engine), `thinking`, `-> Tool <input>`, `<- Tool <time, first lines of the result>`, `writing` and `result` (turns,
ms, cost). In `ask` they go to stderr, so stdout stays the reply. `--debug` adds the server's own log of the turn. `--debug raw` prints every server line whole.

`chat` is a terminal chat on the same session `talk` continues, on the engine the server picks for it. Commands: `/trace`, `/debug` (toggle the views above), `/new`, `/where`,
`/hey <text>` (types into the agent open in herdr), `/session`, `/json` (the last turn), `/quit`. Ctrl-C stops a
running reply, clears a half-typed line, or leaves on an empty one. Piped input works: every line gets its answer.

## HTTP

| Method | Path | Body / query | Returns |
|---|---|---|---|
| GET | /api/info | | machine, version (package.json), sites (PURRBOT_SITES), claude and its version, config file, gateway, running terminals |
| GET | /api/peers | | `tailnet`: machines online, and the purrbots this server found on them over https, each `ok`, `pair` or `site` for the asking page (null without tailscale) |
| GET | /api/sessions | `limit`, `dir` | sessions (id, title, cwd, tag, times) |
| GET | /api/sessions/:id | | messages |
| GET | /api/sessions/:id/tail | `last` (25, at most 2000) | the newest messages with the time of each: `{session, engine, cwd, title, file, bytes, modified, messages: [{role, uuid, at, model?, failed?, blocks}]}`. Only the end of the transcript is read; `file` and `bytes` are null for a talk that only its engine keeps. Pictures are left out |
| POST | /api/sessions/:id/file | `{workspace}` | files the session under its team bot (tag) |
| POST | /api/sessions/:id/fork | `{title?}` | copies the session to a new id (same tag); works while the original is locked |
| GET | /api/sessions/:id/ask | | the menu its herdr pane waits at, or `ask: null`: `{pane, hsession, ask: {question, options: [{n, label, sub?, text?, on?}], cursor, sends?, left?}}`. `on` on every option: a question with several answers, and whether the box is ticked. `left`: seconds until Claude Code says no by itself (admins) |
| POST | /api/sessions/:id/ask | `{choose, text?}`, `{several, text?}` or `{cancel}` | presses the answer into the pane. `several`: the numbers of all boxes that shall be ticked when it is sent. 400: it does not fit the menu; 409: the pane asks something else, or another answer is on its way. Nothing is sent then (admins) |
| GET | /api/orchestra/tree?ws=&bot= | | main + worktree sessions: branch, git, writer, last words; `report` text |
| POST | /api/orchestra/send | `{ws, bot, to: main\|all\|<session>, text}` | ⌘J: idle sessions get a one-shot turn, live ones are typed into |
| POST | /api/orchestra/sync | `{ws, bot, ask?, minutes?}` | ask every worktree, collect, hand to main; poll /api/orchestra/sync/:id |
| POST | /api/orchestra/sync/:id/report | `{session, text}` | a live worktree answers a sync |
| POST | /api/turn | `{prompt, cwd?, sessionId?, engine?, model?, auth?, args?, workspace?, bot?, permissionMode?, turnId?}` | NDJSON: init (with the `engine` that runs it), recall, phase, thinking_delta, delta, assistant, user, result, error. The engine is the first one named by: the turn, its session, the team member, the folder's choice, Settings. No `cwd`: the named bot's folder, else home |
| POST | /api/turn/stop | `{turnId?, sessionId?}` | `{stopped}`; leaving a stream only detaches |
| GET | /api/workspaces | | workspaces |
| GET | /api/workspaces/:id | | one workspace with bots |
| POST | /api/workspaces/new | `{name}` | new empty workspace |
| POST | /api/workspaces/:id/add | `{cwd, name?, title?, soul?, engine?, model?, token?}` | adds an existing folder as a bot |
| POST | /api/workspaces/import | `{type: fleet\|charter\|openbot, path, name?, team?, workspace?, save}` | imported workspace. The same source again: its changes come in, what somebody changed in the app stays, and `changes` says both (charter/README.md). `workspace`: read it again into that one, whatever its team is called there now |
| POST | /api/workspaces/check | `{path}` | a team file, an OpenBot import or a charter folder, checked like a compiler: `{type, ok, bots, teams, lines: [{level, where, text}]}`; an unknown engine is an error with the list of known ones |
| GET | /api/workspaces/:id/charter | | the charter's files as they are, its HEAD commit, and what the checker says about them (`check`) |
| POST | /api/workspaces/:id/charter/members | `{name, role?, engine?, model?, soul?, body?, machine?, token?}` | the member as a commit on a branch of the charter, and in the team at once: `{branch, commit, files, inWorkspace}` |
| PUT | /api/workspaces/:id/bots/:bot | bot fields, `engine` and `model` too (400 for an engine this server does not have) | updated bot |
| POST | /api/bots | `{name, id?, title?, soul?, engine?, model?, token?, cwd?, workspace?}` | new bot (folder made, soul as its AGENTS.md) |
| GET | /api/herdr | | live Claude Code panes in every running herdr session |
| POST | /api/herdr/move | `{sessionIds, workspace?}` | `{moved, skipped, filed}` (working panes never closed) |
| GET | /api/brain | `cwd` | brain status |
| PUT | /api/brain | `{cwd, on}` | recall on/off |
| POST | /api/brain/build?stream=1 | `{cwd, name, title?, model?, workspace?}` | NDJSON: log lines, done / error |
| POST | /api/brain/build/stop | `{cwd}` | `{stopped}`: ends a running build; the brain built before stays |
| POST | /api/brain/search | `{cwd, q, k?}` | `{hits, ms}` |
| GET | /api/brain/graph | `cwd` | real layout (points, links) |
| GET | /api/models, /api/auth | `cwd`, `auth` | model and credential options |
| GET | /api/engines | | the engines a turn can run on, the default first: thClaws, `omp`, other engine plugins (on or off), and Claude Code's `cli`, `pool`, `oneshot` where there is one, with `ready`, `ownModel`, `status` (admins) |
| GET | /api/engines/:id/models | | an engine plugin's own models (`provider/id`), from its `engine/models` call; 409 when it is off (admins) |
| GET/PUT | /api/config, /api/prefs | | settings |
| GET | /api/plugin-library | | `{plugins, dirs, machine}`: every plugin found, its switch, settings, status and log |
| PUT | /api/plugin-library/:id | `{on?, settings?}` | turns it on or off and/or saves its settings (checked against its plugin.json), at once; 409 when it is the sign-in you came in by (tailnet sign-in, for a tailnet login) |
| POST | /api/plugin-library/:id/action/:action | | `{ok, message}`: one of its buttons, answered by the running plugin (409 when off) |
| GET | /api/auth/signin/:id | | public: a sign-in plugin's way out (302 to its provider, with a one-time state in a cookie) |
| GET | /api/auth/signin/:id/callback | `code`, `state` | public: the way back; signs the person in (302 to /), or a page: waiting for approval, blocked, expired |
| GET | /api/users/signin | | admins: `{mode, from, admins, ways, plugins}`: the sign-in mode, the e-mails a sign-in plugin makes admin, each sign-in plugin (`kind` redirect: Google, with its redirect URIs; `kind` proxy: tailnet logins) |
| PUT | /api/users/signin | `{mode?, admins?}` | admins: 409 when PURRBOT_SIGNIN fixes the mode or the new mode would close the way the caller came in |
| GET | /api/session-states | | every live session: `{session, state: need\|work\|idle, title, bot, cwd, pane, hsession}` |
| WS | /api/term | `session`, `cwd`, `model`, `args`, `auth`, `pane` | the Terminal view (PTY) |

## Plugins (server/host/plugin-manager.ts)

The plugin library: folders with a `plugin.json` in purrbot's `plugins/` and in `~/.config/purrbot/plugins`
(`PURRBOT_PLUGIN_DIRS` replaces both). Each plugin that is on runs as its own process and speaks JSON lines with
purrbot; MQTT and the Cloudflare tunnel ship with purrbot this way. Switches and settings live in config.json under
`"plugins"`, written only through `PUT /api/plugin-library/:id` (Settings' own Save leaves them alone). A `pass` field
holds the name of a pass entry; purrbot reads it at start and hands the value to the plugin in its environment.
How to write one: [`plugins/README.md`](../plugins/README.md).

An engine plugin (`"provides": ["engine"]`) adds an engine under its id: `POST /api/turn` with `engine: "<id>"` (or a
folder, a session or Settings set to it) runs the turn on its ACP agent, and answers 409 when the plugin is off or not
ready. purrbot keeps those sessions' transcripts, so `GET /api/sessions` lists them (`engine: "<id>"`) and
`GET /api/sessions/:id` opens them; fork, summon and the terminal answer 409 for them.

Not the same as `GET /api/plugins` / `POST /api/plugins/:name`: those call maw plugins (CLI handlers) on demand,
allowed by `PURRBOT_PLUGINS`.

## Rooms and tasks (server/workspaces/rooms.ts)

Plain JSON under `~/.config/purrbot`: `rooms/<id>.json`, `tasks.json`.

| method | path | body / query | does |
|---|---|---|---|
| GET | `/api/rooms` | `?workspace=` | rooms with count and last message |
| POST | `/api/rooms` | `{workspace, members: [botId], name?}` | one member = direct chat, more = group |
| GET / PUT | `/api/rooms/:id` | `{name?, members?}` | the room with every message |
| POST | `/api/rooms/:id/messages` | `{text, from?}` | you (or a bot, `from: <bot id>`) say something; @mentioned bots answer, else every member in turn; a bot's @mention hands the word on (max 6 hand-offs) |
| GET | `/api/tasks` | `?workspace=` | the task board |
| POST | `/api/tasks` | `{workspace, bot, title, detail?, by?, run?}` | a job for one bot; `run: true` starts it now |
| POST | `/api/tasks/:id/run` | | (re)run: one turn in a fresh session, report in `result` |
| GET / PUT | `/api/tasks/:id` | `{title?, detail?, bot?, status?}` | |
| GET | `/api/data` | | what purrbot keeps, where, how big |
| GET | `/api/data/export` | | workspaces, bots, rooms, tasks as one JSON download |

A bot on another machine (`machine:` in its workspace entry) answers through that machine's purrbot (`PURRBOT_PEERS`).

## Discord

`purrbot discord <bot|folder|oracle>` runs a bot's Discord account. The gateway connection lives in this process
(discord.js). Each allowed message becomes one turn in the bot's folder on its engine, and each chat (thread, channel or DM)
keeps one continuing session (`~/.config/purrbot/discord/<repo>.json`).

- Proxy, like `purrbot talk` (maw hey): when the bot is open and idle in herdr in its folder, the message is
  typed into that pane, and its answer, read from that session (matched by the Discord message id),
  goes back to Discord. Nothing open, or busy: a one-time wake, an ad-hoc turn. `--adhoc` always
  wakes. `--stateless` never types into a pane and never resumes, so
  every message is a fresh one-time turn (no session kept per chat). The status line says which (`-# live in herdr laris-co wQR:p6 · ...` or `-# one-time wake ...`), and the
  answer tags the person who wrote.
- A room with `threadOnMention: true` opens a
  thread on a tagged message and answers there; follow-ups in that thread need no tag and the thread is its own chat
  (its own session; joined threads are kept in `~/.config/purrbot/discord/<repo>.joined.json`). `@bot !here`,
  `!here 30m`, `!here 2h` unlocks a room: untagged messages are answered inline until the room is idle for the set
  time (default 10 min, `here.idleMinutes`); `!lock` locks it now (🔓 / 🔒; in memory, a restart locks every room).
  `access.local.json` beside `access.json` holds this machine's own overrides, merged room by room, key by key;
  `deny: true` silences a room here. `--dry` prints every room's merged policy.
- Who may talk: `access.json` in `~/.config/purrbot/discord/<repo>/` (the format of the Discord channel plugin, so its file can be
  copied there), gated in this order:
  DM allowlist; a room by channel id or its thread's parent, else its guild; room `allowFrom`; `requireMention`
  (a real tag of this bot or a reply to it, never `@here`). `--state <dir>` picks another state folder.
- `--allow-all` (same as `--skip`): a one-time wake runs with Skip all (bypassPermissions), but only for a trusted
  human (top-level `allowFrom` of `access.json`). Anyone else a room lets in keeps the folder's own mode (ask = denied),
  so an open room never hands out a shell. A live herdr pane keeps its own mode.
- Stay / sleep (low resource by default): a chat runs as one-time wakes, so nothing stays open between
  messages. `!stay` from a trusted human (top-level `allowFrom`) moves the chat's own session into a persistent herdr
  pane (`POST /api/sessions/<id>/summon`: the same session), and later messages are typed into it
  (live route). `!sleep` closes that pane (`/release`, refused while it works) and the chat wakes per message again, on
  the same session, so nothing it learned in the pane is lost. Anyone else gets 🚫. The CLI does the same with
  `purrbot summon <session>` / `purrbot release <session>`.
- Bot key: `DISCORD_BOT_TOKEN`, else `pass show discord/<repo>-token` (`--token-pass <path>`). Never printed.
- In Discord: the ack reaction from `access.json`, typing while it works, one status line edited as tools run
  (`-# Bash · Read`), the answer in 2000-character chunks, the first replying to the message. `!new` starts a fresh
  session for that chat; `!where` asks where it runs.
- Only one body per bot: stop whatever else answers with that bot key before running this, or both answer.
