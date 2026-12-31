# The contract: what the backend answers

The Bun backend (`server/`) is the specification of the Rust one. This folder and `scripts/contract/` hold it in a form a
machine can check: every route was asked, good and bad, by an admin, by a user and by nobody, and the answers are in
[`test/contract/golden/`](../../test/contract/golden). A check asks another server the same questions and says, route by
route, what is the same, what differs and what is not there yet.

[`openapi.json`](openapi.json) is the document the Bun server gives at `/openapi/json`: every route with its parameters,
bodies and descriptions. [`schemas.json`](schemas.json) is what each route accepts, for the Rust server to check against.

## Three commands

```bash
bun scripts/contract check ./target/debug/purrclaws                       # start this server, ask everything, compare
bun scripts/contract check --group rooms,tasks ./target/debug/purrclaws   # only your part; --only rooms/new for one case
bun scripts/contract record                                               # write down what the Bun backend answers now
```

On a machine that is not busy all of it takes about 15 seconds, one group 1 to 10. `check` needs bun 1.4.5, git and the real omp (it says
how to get it when it is not there), and neither `bun install` nor a built web page: run it where the server was compiled. `record`, and `check bun`, run the Bun backend: after `bun install` and `bun --bun vite build`.

`check` ends with 0 only when everything it was told to ask is the same; with 1 when something differs, is missing (501, or the
404 of an unknown path), has no recorded answer or did not run; with 2 for a wrong command line. A server that ends or hangs in the
middle of a group is not asked the rest of it: the group says how it ended and what its log said last, a panic for instance. An agent
reads `--brief` (only what is not the same) or `--json`; `--report out.md` writes it for a pull request. Options may stand before or after the server's
command; after `--` everything belongs to the command.

To look around by hand, or to check the same server many times:

```bash
bun scripts/contract serve ./target/debug/purrclaws    # prints http://127.0.0.1:<port>; "serve bun" is the Bun backend
bun scripts/contract check http://127.0.0.1:<port>     # it gets a fresh home before every group
```

Here the groups are asked one after the other, which takes longer, and by one check at a time: a second one is told to wait.

**The questions write, delete, import and reset.** So `check` asks a running server only when its home was made by this tool. Any
other one, your own purrbot for instance, is refused: `GET /api/info` is all it is ever asked.

## What the server under test gets

Each group of cases runs on a server of its own, on a copy of the made-up home [`test/contract/seed/home`](../../test/contract/seed/home).
The server is started with these variables and **no others** (`environment()` in [`server.ts`](../../scripts/contract/server.ts)):

| variable | value |
|---|---|
| `PURRBOT_PORT` | the port to listen on, on 127.0.0.1 |
| `HOME`, `PURRBOT_DATA_DIR`, `PURRBOT_HOME`, `PURRBOT_UPLOADS` | the home, and `.config/purrbot`, `.purrbot`, `.cache/purrbot/uploads` in it |
| `PATH` | one folder: `git`, `sh`, `unzip`, `bun` and a few small tools, and stand-ins for `omp`, `thclaws`, `direnv`, `pass`, `ghq`, `ps`. No herdr, tailscale, maw or claude |
| `PURRBOT_MACHINE` | `testbox` |
| `PURRBOT_KEEPER` | `0`: nothing wakes long runs behind the test's back |
| `PURRBOT_SITES`, `PURRBOT_PAIR_BASE`, `PURRBOT_TAILNET_USERS` | `https://site.example`, `https://testbox.example`, `owner@example.com` |
| `PURRBOT_PLUGIN_DIRS`, `PURRBOT_PLUGINS`, `PURRBOT_CHARTER`, `GHQ_ROOT`, `PASSWORD_STORE_DIR` | folders in the home; `hello-maw,ghost` |
| `PURRCLAWS_ROOT`, `PURRCLAWS_DIST` | this repo, and a stand-in for the built web page |
| `PURRCLAWS_GLM_KEY_FILE`, `THCLAWS_BIN` | a made-up key, the thClaws stand-in |
| `TS_SOCKET` | a file that is not there: this machine's own tailscale is never asked |
| `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` | an address where nobody listens, so an HTTP client that honours them reaches nothing outside this computer |

The homes are made in `~/.cache/purrclaws-contract` and are gone when the check ends; `--keep` leaves them, with each server's log
beside its home. `CONTRACT_TMP` names another folder, which a home folder that is itself a git repository needs: a turn in a folder
of the test home that is in no repository would work in that one. More variables for your server: `--env NAME=value`. A server that says it lives in another home (`configFile` in `GET /api/info`) is
stopped before anything else is asked.

**No model is asked, and every answer is the same each time.** The Bun server starts its engines as programs, and here those are
stand-ins ([`fake-thclaws.ts`](../../test/fixtures/fake-thclaws.ts), [`omp.ts`](../../test/contract/bin/omp.ts)). A server with its engines inside runs the real
ones, and they ask a model that follows a script ([`model.ts`](../../scripts/contract/model.ts)), which says what the stand-ins say:

- thClaws, over OpenAI's API: one tool call `Ls {"path": <the folder>}`, then `สวัสดี first: <prompt>` in a new session and `สวัสดี again: <prompt>`
  in a continued one; 1200 tokens in (1000 cached), 40 out. `FAIL` in the prompt fails, `SLOW` counts until it is stopped.
- omp, over Anthropic's: `You said: <prompt>`; `write <name>` and `run <word>` ask first, `think` thinks, `fail` fails, `slow` counts
  until it is stopped.

`check` and `serve` start that model by themselves and name it in `ZAI_BASE_URL`, the variable a server reads for Z.ai's address (`--env
ZAI_BASE_URL=...` names another one; `CONTRACT_MODEL_LOG=<file>` keeps what it was asked). Such a server also finds in its home what
only it needs ([`engines.ts`](../../scripts/contract/engines.ts)): thClaws' own session files of the seed's talks, and omp's package. omp
reads no such variable, so the home also gets a `models.yml` of omp's own, in the folder the server gives it, that names the model.

## How answers are compared

Status, body, and the headers a client reads (`content-type`, `cache-control`, `etag`, `location`, `content-disposition`,
`access-control-*`, the shape of `set-cookie`). The order of an object's keys does not count, the order of a list does. What
changes from run to run is written as a mark:

| mark | stands for |
|---|---|
| `<home>`, `<home->`, `<home%>` | the home's path, as folder names write it, as an address writes it |
| `<now>`, `<now, ISO>`, `<now + 7 days>`, `<today>` | a time of this run. Times of the seed are compared as they are |
| `<ms>` | how long something of this run took |
| `<version>` | the release a server is from |
| `<uuid new-chat.1>`, `<id …>`, `<etag …>` | an id: the first unknown one in the answer of case `new-chat`. It keeps its mark for the rest of the group |
| `<room>`, `<chat>` | an id a case gave a name, to use it later: `{room}` in a request |
| `<what the JSON parser says>`, `<what the parser says>`, `<no such file>` | words that are a runtime's, not ours |
| `<bytes: a number>` | a value that a machine or a moment decides, and what kind it is |

A password hash or a key of the test home in any answer is a fault, whatever was recorded.

Routes that differ in one and the same way are told once, with all their names: it is one cause, most of the time.

**Wanted differences** go into [`allowed.json`](../../test/contract/allowed.json) with their reason, best with `instead`: what is
right there. A place may have a `*` (`*.apiMs`: every one). A script that must stop earlier here has `{"failed": <why>}`. Most bugs found
in the old backend are in it already, and [`parity.md`](parity.md) lists them all; a full check names the rows that nothing needs any more.

## Changing it

- **A case**: one line in [`scripts/contract/cases/`](../../scripts/contract/cases), then `record --group <group>` and look at the new file in
  `golden/`. A case sees what the ones before it in its group wrote.
- **The home**: files under `test/contract/seed/home` (its marks `@HOME@`, `@DOT@` … are explained in [`seed.ts`](../../scripts/contract/seed.ts));
  pictures, zips, the brain, the long session and the people come from `bun scripts/contract/make-seed.ts`. Everything in it is made up.
- **The Bun backend** (`server/`, `plugins/`): `record`, and look at what changed in `golden/`. CI asks it on every push whether it
  still answers as recorded.
- **The tool**: `bun test test/contract`.

Answers are recorded with bun 1.4.5, on a Mac or on Linux: both give the same files.

## What is not asked, and why

Every route has a case. These have only their refusals, or not their best answer:

- The good case of `POST /api/proof/run`: it starts Claude Code's engines, and there is no Claude Code here. `GET /api/models` has
  nobody to ask for the same reason, and answers an empty list.
- A turn of a person with role user who is let in: the old backend runs it on `claude -p` in a sandbox. Every refusal is asked.
- herdr with panes in it (wake, summon, send, move, answering a menu), and showing one: it would open windows on whoever's desk
  runs the check. What the routes say without herdr is asked.
- Searching and building a brain (`maw` is not here), Google's half of its sign-in, other machines on a tailnet.
- `/otel/v1/*`: Claude Code's own telemetry, not in the route table.

## The groups

<!-- groups -->

| group | what | issue | cases |
|---|---|---|--:|
| `shell` | The page and its files, methods, other sites, the API document | #6 | 39 |
| `roles` | Who may call which route | #6 | 486 |
| `people` | Who I am, my password, tokens and passkeys; the admin's People page | #6 | 59 |
| `signin` | Signing in and out: password, invite, passkey, a sign-in plugin, the sign-in modes | #6 | 48 |
| `settings` | Settings, prefs, engines, credentials, reset | #6 | 38 |
| `system` | This server, its machine and its neighbours | #6, #11 | 28 |
| `turns` | A turn on thClaws: the stream, what is kept of it, one writer, Stop | #7 | 39 |
| `omp` | A turn on omp (ACP): the stream, the Allow / Deny cards, one writer, Stop | #8 | 16 |
| `sessions` | Sessions: the list, the messages, who writes, health, sleep, rename, fork | #9 | 92 |
| `claude-code` | Sessions of Claude Code in an older home: a rename, a fork, a 304 | #9 | 15 |
| `events` | The stream a page listens to (Server-Sent Events) | #9 | 3 |
| `files` | Pictures named in a reply, uploads, GitHub links | #9 | 17 |
| `proof` | What each turn ran on and how long it took | #9 | 14 |
| `teams` | Workspaces and their bots, icons, wake and sleep | #10 | 99 |
| `charter` | Teams that come from a charter repository | #10 | 24 |
| `rooms` | Rooms: chats with one or more bots | #10 | 22 |
| `tasks` | Tasks: a job for one bot | #10 | 23 |
| `herdr` | Panes, agents and machines, where herdr is not installed | #11 | 18 |
| `term` | The terminal over a WebSocket | #11 | 9 |
| `hub` | One line to a bot's sessions, and a report from all its worktrees | #11 | 23 |
| `plugins` | The plugin library, and maw plugins | #12 | 25 |
| `brain` | A folder's memory: what is built, its map, one memory; maw is not here | #12 | 24 |
| `mcp` | purrbot as an MCP server: the same API, as the token's person | #12 | 14 |
| `debug` | What happens behind the page | #12 | 7 |
| `data` | Your data: where it is, taking it out, bringing it back | #12 | 7 |
| `edges` | What the first cases left out: limits, long names, a person's own view, wrong MCP | #5, #58 | 225 |
| `chains` | One word that starts several turns: a room's hand-over, MCP, a whole team | #5, #58 | 7 |
| `engine-plugin` | An engine that a plugin brings: off, on, a chat on it, and off again | #12, #58 | 19 |
| | **all 28 groups** | | **1440** |

<!-- end -->

## The routes

<!-- routes -->

| method | path | role | defined in `server/` | asked in (cases) |
|---|---|---|---|---|
| any | `/*` | user | [routes/static.ts](../../server/routes/static.ts) | shell 15, signin 2, system 1 |
| any | `/api/*` | user | [routes/static.ts](../../server/routes/static.ts) | shell 9, edges 1 |
| GET | `/api/agents` | admin | [routes/herdr.ts](../../server/routes/herdr.ts) | herdr 2, edges 1 |
| GET | `/api/approvals` | user | [routes/chat.ts](../../server/routes/chat.ts) | omp 3, edges 2, turns 1, chains 1 |
| POST | `/api/approvals/:id` | user | [routes/chat.ts](../../server/routes/chat.ts) | turns 3, omp 3, engine-plugin 1 |
| POST | `/api/approvals/ask` | admin | [routes/chat.ts](../../server/routes/chat.ts) | turns 2 |
| GET | `/api/audit` | admin | [routes/system.ts](../../server/routes/system.ts) | system 3 |
| GET | `/api/auth` | admin | [routes/config.ts](../../server/routes/config.ts) | settings 7 |
| POST | `/api/auth/invite` | public | [routes/users.ts](../../server/routes/users.ts) | signin 6 |
| POST | `/api/auth/login` | public | [routes/users.ts](../../server/routes/users.ts) | signin 11 |
| POST | `/api/auth/logout` | public | [routes/users.ts](../../server/routes/users.ts) | signin 2 |
| POST | `/api/auth/passkey/options` | public | [routes/users.ts](../../server/routes/users.ts) | signin 3 |
| POST | `/api/auth/passkey/verify` | public | [routes/users.ts](../../server/routes/users.ts) | signin 3, people 1 |
| GET | `/api/auth/signin/:id` | public | [routes/signin.ts](../../server/routes/signin.ts) | signin 3 |
| GET | `/api/auth/signin/:id/callback` | public | [routes/signin.ts](../../server/routes/signin.ts) | signin 4 |
| DELETE | `/api/bot-memory` | admin | [routes/users.ts](../../server/routes/users.ts) | people 2 |
| GET | `/api/bot-memory` | admin | [routes/users.ts](../../server/routes/users.ts) | people 5, turns 1 |
| POST | `/api/bots` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 8, edges 5, charter 1 |
| DELETE | `/api/bots/icon` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 2, edges 1 |
| GET | `/api/bots/icon` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 5, edges 1 |
| PUT | `/api/bots/icon` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 4, edges 2 |
| POST | `/api/bots/identities` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 2, edges 1 |
| GET | `/api/brain` | admin | [routes/brain.ts](../../server/routes/brain.ts) | brain 3 |
| PUT | `/api/brain` | admin | [routes/brain.ts](../../server/routes/brain.ts) | brain 3, edges 3 |
| POST | `/api/brain/build` | admin | [routes/brain.ts](../../server/routes/brain.ts) | brain 4 |
| GET | `/api/brain/graph` | admin | [routes/brain.ts](../../server/routes/brain.ts) | brain 2, edges 1 |
| GET | `/api/brain/node` | admin | [routes/brain.ts](../../server/routes/brain.ts) | brain 8, edges 3 |
| GET | `/api/brain/overview` | admin | [routes/brain.ts](../../server/routes/brain.ts) | brain 2, edges 1 |
| POST | `/api/brain/search` | admin | [routes/brain.ts](../../server/routes/brain.ts) | edges 3, brain 2 |
| GET | `/api/config` | admin | [routes/config.ts](../../server/routes/config.ts) | settings 3, shell 1 |
| PUT | `/api/config` | admin | [routes/config.ts](../../server/routes/config.ts) | settings 7, edges 4 |
| GET | `/api/data` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | data 1 |
| GET | `/api/data/export` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | data 3 |
| POST | `/api/data/import` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | data 4 |
| GET | `/api/debug` | admin | [routes/debug.ts](../../server/routes/debug.ts) | debug 1, edges 1 |
| POST | `/api/debug/client` | admin | [routes/debug.ts](../../server/routes/debug.ts) | debug 3, edges 1 |
| GET | `/api/debug/handlers` | admin | [routes/debug.ts](../../server/routes/debug.ts) | debug 1 |
| GET | `/api/debug/routes` | admin | [routes/debug.ts](../../server/routes/debug.ts) | debug 1 |
| GET | `/api/engines` | admin | [routes/config.ts](../../server/routes/config.ts) | settings 2, engine-plugin 2, plugins 1 |
| GET | `/api/engines/:id/models` | admin | [routes/config.ts](../../server/routes/config.ts) | settings 3, engine-plugin 2, edges 1 |
| GET | `/api/events` | user | [routes/events.ts](../../server/routes/events.ts) | events 3 |
| GET | `/api/file` | admin | [routes/chat.ts](../../server/routes/chat.ts) | files 7, edges 3 |
| POST | `/api/github` | admin | [routes/chat.ts](../../server/routes/chat.ts) | files 4, edges 2 |
| GET | `/api/herdr` | admin | [routes/herdr.ts](../../server/routes/herdr.ts) | herdr 2 |
| GET | `/api/herdr/layout` | admin | [routes/herdr.ts](../../server/routes/herdr.ts) | herdr 1, edges 1 |
| GET | `/api/herdr/map` | admin | [routes/herdr.ts](../../server/routes/herdr.ts) | herdr 1 |
| POST | `/api/herdr/move` | admin | [routes/herdr.ts](../../server/routes/herdr.ts) | herdr 2, edges 2 |
| POST | `/api/herdr/show` | admin | [routes/herdr.ts](../../server/routes/herdr.ts) | herdr 3, edges 2 |
| GET | `/api/herdr/targets` | admin | [routes/herdr.ts](../../server/routes/herdr.ts) | herdr 1, edges 1 |
| GET | `/api/info` | user | [routes/system.ts](../../server/routes/system.ts) | system 3 |
| GET | `/api/keep` | admin | [routes/team.ts](../../server/routes/team.ts) | sessions 2 |
| POST | `/api/local/:act` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 3, edges 2 |
| POST | `/api/local/status` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 2, edges 1 |
| GET | `/api/machines` | admin | [routes/plugins.ts](../../server/routes/plugins.ts) | herdr 1 |
| GET | `/api/machines/:machine/pane/:pane` | admin | [routes/plugins.ts](../../server/routes/plugins.ts) | herdr 4, edges 3 |
| GET | `/api/me` | user | [routes/users.ts](../../server/routes/users.ts) | people 14, signin 9, shell 2, system 1 |
| GET | `/api/me/passkeys` | user | [routes/users.ts](../../server/routes/users.ts) | people 2 |
| DELETE | `/api/me/passkeys/:id` | user | [routes/users.ts](../../server/routes/users.ts) | people 1, edges 1 |
| POST | `/api/me/passkeys/options` | user | [routes/users.ts](../../server/routes/users.ts) | people 3 |
| POST | `/api/me/passkeys/verify` | user | [routes/users.ts](../../server/routes/users.ts) | people 3 |
| POST | `/api/me/password` | user | [routes/users.ts](../../server/routes/users.ts) | people 6 |
| GET | `/api/me/tokens` | user | [routes/users.ts](../../server/routes/users.ts) | people 2 |
| POST | `/api/me/tokens` | user | [routes/users.ts](../../server/routes/users.ts) | people 4, edges 1 |
| DELETE | `/api/me/tokens/:id` | user | [routes/users.ts](../../server/routes/users.ts) | people 2, edges 1 |
| GET | `/api/models` | user | [routes/config.ts](../../server/routes/config.ts) | settings 1, edges 1 |
| GET | `/api/omp/models` | admin | [routes/config.ts](../../server/routes/config.ts) | settings 1 |
| POST | `/api/orchestra/reply` | admin | [routes/orchestra.ts](../../server/routes/orchestra.ts) | hub 4, edges 1 |
| POST | `/api/orchestra/send` | admin | [routes/orchestra.ts](../../server/routes/orchestra.ts) | hub 7, edges 3, chains 1 |
| POST | `/api/orchestra/sync` | admin | [routes/orchestra.ts](../../server/routes/orchestra.ts) | hub 3, edges 2 |
| GET | `/api/orchestra/sync/:id` | admin | [routes/orchestra.ts](../../server/routes/orchestra.ts) | hub 3 |
| POST | `/api/orchestra/sync/:id/report` | admin | [routes/orchestra.ts](../../server/routes/orchestra.ts) | hub 3 |
| GET | `/api/orchestra/tree` | admin | [routes/orchestra.ts](../../server/routes/orchestra.ts) | hub 5, edges 3 |
| GET | `/api/pair` | admin | [routes/system.ts](../../server/routes/system.ts) | system 2 |
| POST | `/api/pair` | admin | [routes/system.ts](../../server/routes/system.ts) | system 4 |
| GET | `/api/peer` | admin | [routes/system.ts](../../server/routes/system.ts) | shell 4, system 3, edges 1 |
| GET | `/api/peers` | admin | [routes/system.ts](../../server/routes/system.ts) | system 1 |
| GET | `/api/plugin-library` | admin | [routes/plugins.ts](../../server/routes/plugins.ts) | plugins 3 |
| PUT | `/api/plugin-library/:id` | admin | [routes/plugins.ts](../../server/routes/plugins.ts) | plugins 10, edges 3, engine-plugin 2, signin 1 |
| POST | `/api/plugin-library/:id/action/:action` | admin | [routes/plugins.ts](../../server/routes/plugins.ts) | plugins 5, edges 1 |
| GET | `/api/plugins` | admin | [routes/plugins.ts](../../server/routes/plugins.ts) | plugins 1 |
| POST | `/api/plugins/:name` | admin | [routes/plugins.ts](../../server/routes/plugins.ts) | plugins 6, edges 2 |
| GET | `/api/pool` | admin | [routes/system.ts](../../server/routes/system.ts) | settings 1, system 1 |
| GET | `/api/pool/omp` | admin | [routes/system.ts](../../server/routes/system.ts) | system 1, omp 1, engine-plugin 1 |
| POST | `/api/pool/release` | admin | [routes/system.ts](../../server/routes/system.ts) | system 3, edges 1 |
| GET | `/api/prefs` | admin | [routes/config.ts](../../server/routes/config.ts) | settings 3 |
| PUT | `/api/prefs` | admin | [routes/config.ts](../../server/routes/config.ts) | settings 4, edges 3, shell 1, omp 1 |
| GET | `/api/proof` | admin | [routes/chat.ts](../../server/routes/chat.ts) | proof 3, turns 1, edges 1 |
| POST | `/api/proof/run` | admin | [routes/chat.ts](../../server/routes/chat.ts) | proof 1 |
| GET | `/api/proof/started` | admin | [routes/chat.ts](../../server/routes/chat.ts) | proof 3, turns 1, edges 1 |
| GET | `/api/repos` | admin | [routes/system.ts](../../server/routes/system.ts) | system 1 |
| POST | `/api/reset` | admin | [routes/config.ts](../../server/routes/config.ts) | settings 4 |
| GET | `/api/roles` | admin | [app.ts](../../server/app.ts) | roles 4 |
| GET | `/api/rooms` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | rooms 4 |
| POST | `/api/rooms` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | rooms 6, edges 2 |
| GET | `/api/rooms/:id` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | rooms 4, shell 1 |
| PUT | `/api/rooms/:id` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | rooms 4, edges 2 |
| POST | `/api/rooms/:id/messages` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | rooms 5, chains 2 |
| GET | `/api/session-states` | user | [routes/system.ts](../../server/routes/system.ts) | system 1, turns 1, omp 1, edges 1 |
| GET | `/api/sessions` | user | [routes/sessions.ts](../../server/routes/sessions.ts) | edges 8, sessions 7, claude-code 2, shell 1, turns 1, engine-plugin 1 |
| GET | `/api/sessions/:id` | user | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 7, edges 5, claude-code 4, turns 2, engine-plugin 2, shell 1, omp 1 |
| GET | `/api/sessions/:id/ask` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 1 |
| POST | `/api/sessions/:id/ask` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 3, edges 2 |
| POST | `/api/sessions/:id/file` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 4, edges 4, claude-code 1 |
| POST | `/api/sessions/:id/fork` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 4, edges 2, claude-code 1, engine-plugin 1 |
| POST | `/api/sessions/:id/fork-herdr` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | edges 4, sessions 3 |
| GET | `/api/sessions/:id/health` | user | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 6, edges 4, claude-code 2 |
| GET | `/api/sessions/:id/keep` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 5, edges 1 |
| POST | `/api/sessions/:id/keep` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 8, edges 7 |
| GET | `/api/sessions/:id/meta` | user | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 10, claude-code 2, edges 2, turns 1, debug 1 |
| POST | `/api/sessions/:id/open-herdr` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 1, edges 1 |
| POST | `/api/sessions/:id/release` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 2 |
| POST | `/api/sessions/:id/rename` | user | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 6, edges 3, claude-code 1 |
| POST | `/api/sessions/:id/send` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 3, edges 2 |
| GET | `/api/sessions/:id/status` | user | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 9, proof 2, edges 2, turns 1, claude-code 1, engine-plugin 1 |
| POST | `/api/sessions/:id/summon` | admin | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 3, edges 3, engine-plugin 1 |
| GET | `/api/sessions/:id/writer` | user | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 3, edges 2, turns 1, omp 1 |
| GET | `/api/sessions/table` | user | [routes/sessions.ts](../../server/routes/sessions.ts) | sessions 5, edges 3, turns 1, claude-code 1 |
| GET | `/api/spaces` | admin | [routes/herdr.ts](../../server/routes/herdr.ts) | herdr 1 |
| GET | `/api/tasks` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | tasks 3 |
| POST | `/api/tasks` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | tasks 6, edges 3 |
| GET | `/api/tasks/:id` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | tasks 5 |
| PUT | `/api/tasks/:id` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | tasks 5, edges 4 |
| POST | `/api/tasks/:id/run` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | tasks 4 |
| GET | `/api/tasks/stats` | admin | [routes/rooms.ts](../../server/routes/rooms.ts) | tasks 3 |
| GET | `/api/teams` | admin | [routes/team.ts](../../server/routes/team.ts) | charter 4, edges 3 |
| GET | `/api/term` | admin | [routes/term.ts](../../server/routes/term.ts) | term 9 |
| GET | `/api/timings` | user | [routes/timings.ts](../../server/routes/timings.ts) | proof 5, edges 4, turns 1 |
| POST | `/api/turn` | user | [routes/chat.ts](../../server/routes/chat.ts) | turns 22, omp 9, engine-plugin 6, edges 4, plugins 1, chains 1 |
| POST | `/api/turn/stop` | user | [routes/chat.ts](../../server/routes/chat.ts) | turns 3, omp 2, edges 2, tasks 1, engine-plugin 1 |
| POST | `/api/upload` | user | [routes/chat.ts](../../server/routes/chat.ts) | files 6, edges 3, settings 1 |
| GET | `/api/users` | admin | [routes/users.ts](../../server/routes/users.ts) | people 2 |
| DELETE | `/api/users/:id` | admin | [routes/users.ts](../../server/routes/users.ts) | people 2, edges 1 |
| PUT | `/api/users/:id` | admin | [routes/users.ts](../../server/routes/users.ts) | people 5, edges 5 |
| POST | `/api/users/invite` | admin | [routes/users.ts](../../server/routes/users.ts) | people 5, edges 2, signin 1 |
| GET | `/api/users/settings` | admin | [routes/users.ts](../../server/routes/users.ts) | people 1 |
| PUT | `/api/users/settings` | admin | [routes/users.ts](../../server/routes/users.ts) | people 3, edges 1 |
| GET | `/api/users/signin` | admin | [routes/signin.ts](../../server/routes/signin.ts) | signin 1 |
| PUT | `/api/users/signin` | admin | [routes/signin.ts](../../server/routes/signin.ts) | signin 6 |
| GET | `/api/where` | admin | [routes/system.ts](../../server/routes/system.ts) | system 2, edges 2 |
| GET | `/api/working` | user | [routes/system.ts](../../server/routes/system.ts) | system 1, turns 1, omp 1, edges 1 |
| GET | `/api/workspaces` | user | [routes/team.ts](../../server/routes/team.ts) | teams 2, settings 1, data 1, edges 1 |
| DELETE | `/api/workspaces/:ws` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 2, edges 2 |
| GET | `/api/workspaces/:ws` | user | [routes/team.ts](../../server/routes/team.ts) | teams 6, edges 3, charter 1 |
| any | `/api/workspaces/:ws/:what` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 9, edges 1 |
| POST | `/api/workspaces/:ws/add` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 7, edges 3 |
| PUT | `/api/workspaces/:ws/bots/:bot` | admin | [routes/team.ts](../../server/routes/team.ts) | edges 8, teams 7, chains 1 |
| any | `/api/workspaces/:ws/bots/:bot/:act` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 4, edges 2 |
| POST | `/api/workspaces/:ws/bots/:bot/trust` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 2 |
| GET | `/api/workspaces/:ws/charter` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 3, charter 1 |
| GET | `/api/workspaces/:ws/charter/file` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 2, charter 1 |
| POST | `/api/workspaces/:ws/charter/members` | admin | [routes/team.ts](../../server/routes/team.ts) | charter 9 |
| POST | `/api/workspaces/check` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 15, edges 4 |
| POST | `/api/workspaces/import` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 8, charter 7, edges 5 |
| POST | `/api/workspaces/new` | admin | [routes/team.ts](../../server/routes/team.ts) | teams 6, edges 3 |
| any | `/mcp` | user | [routes/mcp.ts](../../server/routes/mcp.ts) | edges 23, mcp 14 |
| GET | `/openapi` | admin | [http/openapi.ts](../../server/http/openapi.ts) | shell 1 |
| GET | `/openapi/json` | admin | [http/openapi.ts](../../server/http/openapi.ts) | shell 3 |

<!-- end -->

## What no question asks

[branches.md](branches.md) lists the branches of the Bun server's routes that no recorded question runs. It is written
by `bun --bun vite build && bun scripts/contract/branches.ts`, on purpose and not by CI. CI does check that
[parity.md](parity.md) is what `check --parity` writes.
