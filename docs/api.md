# The HTTP API

Everything the page does goes over this API, and so do [the command line](cli.md), the SDK and the iPhone app. The server listens
on `http://127.0.0.1:4747`, on this computer only. Requests and answers are
JSON, unless a row below says otherwise. The server's own page at `/openapi` shows the routes with their fields and lets you try
them; `/openapi/json` is the same as an OpenAPI document. Both are for admins.

```bash
curl http://127.0.0.1:4747/api/engines -H "Authorization: Bearer $PURRBOT_TOKEN"
```

## Who may ask

| you come with | you are |
|---|---|
| `Authorization: Bearer pbt_…`, an API token (Settings → Account → API tokens) | the person it belongs to |
| the cookie of a sign-in | that person |
| the pairing token, as a cookie or as `Authorization: Bearer …` | an admin |
| a tailnet login that `tailscale serve` names | its owner is an admin, anybody else waits for approval |
| nothing, from the same computer | an admin, when the server runs [without a container](../README.md#without-a-container) |

The tables say who may call a route: **public** before signing in, **user** anybody who is signed in, **admin** admins only. A
person with role user sees their own chats only, also where a list would hold more. [How it is decided](rust.md#who-gets-in).

## Errors

An error is `{"error": "…"}` with its status, in words that can be shown to a person.

| status | means |
|---|---|
| 400 | the request makes no sense: no prompt, an engine that does not exist |
| 401, 403 | nobody is signed in; you may not |
| 404 | there is no such thing, or no such route |
| 409 | not now: somebody else writes this session (`writer` says who), or its engine is not ready |
| 422 | a field is wrong; `on` and `property` name it |
| 429 | too much at once |

## A turn

`POST /api/turn` runs one message and answers with NDJSON: one JSON object per line, while it happens.

```bash
curl -N http://127.0.0.1:4747/api/turn -H "Authorization: Bearer $PURRBOT_TOKEN" -H 'content-type: application/json' \
  -d '{"prompt": "What is in this folder?", "cwd": "/home/purr/garden"}'
```

| `type` | carries |
|---|---|
| `init` | `sessionId`, `model`, `cwd`, and in `claudeCode` the engine and its version (an old name) |
| `recall` | the notes that were found for this message, when the folder has a brain |
| `phase` | `thinking`, `writing` or `tool` |
| `thinking_delta`, `delta` | the next piece of `text` |
| `assistant`, `user` | a finished message in `blocks`: text, tool calls, tool results |
| `approval` | a tool call that waits: `id`, `tool`, `input`. Answer it with `POST /api/approvals/<id>` |
| `approval_done` | it was answered: `allow` |
| `result` | the end: `subtype` (`success` or why not), `isError`, `ms`, `turns`, `denied`, `tokens` |
| `error` | the end, with a `message` |

- With `sessionId` the chat goes on, on the engine it began with; asking for another one is a 409.
- A new chat runs on the first engine somebody names: the turn, the team member (`workspace` and `bot`), the folder's choice,
  Settings, and else thClaws.
- `permissionMode`: `default` asks before a tool that changes something, `acceptEdits` lets it change files in the folder, `plan`
  only plans, `bypassPermissions` asks nothing.
- Whoever stops reading only stops reading. The turn runs to its end; `POST /api/turn/stop` ends it.

## What changes, as it changes

`GET /api/events` is a stream of Server-Sent Events, one JSON object per `data:` line. They name what changed, they do not carry
it: read it again then. The first one is `{"type":"hello"}`; a second one means that some were lost, so read everything again.

`sessions.changed` · `turn.started` · `turn.ended` · `working.changed` · `approvals.changed` · `agents.changed` ·
`rooms.changed` · `tasks.changed` · `plugins.changed` · `proof.changed` · `audit.changed`

## MCP

`/mcp` gives other agents these tools over streamable HTTP, as the person whose API token they bring:

`whoami` · `list_bots` · `list_chats` · `read_chat` · `send_message` · `list_permission_asks` · `answer_permission` · `stop_turn`,
and for admins `api_get` and `api_call`, which reach every route below.

## The routes

`:id` stands for a part you fill in; `*` in front for every method. A field with `?` can be left out.

### Chat

| route | who | takes | does |
|---|---|---|---|
| `POST /api/turn` | user | `{prompt, cwd?, sessionId?, workspace?, bot?, engine?, model?, auth?, args?, permissionMode?, attachments?, turnId?}` | runs one turn and streams it ([below](#a-turn)) |
| `POST /api/turn/stop` | user | `{turnId?, sessionId?}` | stops that turn; `{stopped}` |
| `GET /api/approvals` | user | `?session=` | the tool calls that wait for Allow or Deny |
| `POST /api/approvals/:id` | user | `{allow, always?, reason?}` | answers one; the turn goes on |
| `POST /api/approvals/ask` | admin |  | the question of the Bun server's `claude -p` engine; no engine here asks this way |
| `POST /api/upload` | user | the file as the body, `?name=&type=` | keeps a file (20 MB at most) for a turn: put its `{path, mediaType}` in `attachments` |
| `GET /api/file` | admin | `?path=` | an image on the server's disk that an answer names |
| `GET /api/proof` | admin | `?limit=` | which engine, model and key each turn really ran on, newest first |
| `GET /api/proof/started` | admin | `?dir=` | the sessions whose first turn was asked for this folder |
| `POST /api/proof/run` | admin |  | one tiny turn on every engine that is ready |
| `GET /api/timings` | user | `?since=&oracle=&limit=` | when each turn was asked, started, first answered and ended |
| `POST /api/github` | admin | `{paths}` | the GitHub address of each path |

### Sessions

A session is one chat, whatever its engine. Its id never changes, also when it goes on in a terminal or in herdr.

| route | who | takes | does |
|---|---|---|---|
| `GET /api/sessions` | user | `?limit=&dir=` | the sessions, newest first; with `dir` those of one folder |
| `GET /api/sessions/table` | user | `?limit=&refresh=` | the same with who, project and folder |
| `GET /api/sessions/:id` | user |  | its messages |
| `GET /api/sessions/:id/tail` | user | `?last=` (25, at most 2000) | the newest messages, each with its time, and which engine and folder; reads only the end of the transcript |
| `GET /api/sessions/:id/meta` | user |  | its folder and title |
| `POST /api/sessions/:id/rename` | user | `{title}` | a new title |
| `POST /api/sessions/:id/fork` | admin | `{title?}` | a copy that goes on by itself |
| `POST /api/sessions/:id/file` | admin | `{workspace?}` | puts it under the team member who lives in its folder |
| `GET /api/sessions/:id/writer` | user |  | who writes it now: a turn, a terminal, a herdr pane, or `null` |
| `GET /api/sessions/:id/status` | user |  | what runs it now, else what its last turn ran on |
| `GET /api/sessions/:id/health` | user | `?lines=` | why it may not answer: each check with `ok`, `warn` or `bad`, and what to do |
| `POST /api/sessions/:id/send` | admin | `{text}` | types into the terminal or pane that has it open |
| `GET /api/sessions/:id/ask` | admin |  | the question its herdr pane waits at, or `ask: null` |
| `POST /api/sessions/:id/ask` | admin | `{choose, text?}`, `{several, text?}` or `{cancel}` | answers it |
| `GET /api/sessions/:id/keep` | admin | `?cwd=` | how it lives between messages |
| `POST /api/sessions/:id/keep` | admin | `{sleep, quietMin?, cwd?, hsession?}` | `adhoc` (sleeps), `longrun` (stays awake in herdr), or `null` for the folder's choice |
| `POST /api/sessions/:id/summon` | admin | `{hsession?, show?, quietMin?}` | opens it in a herdr pane and keeps it awake |
| `POST /api/sessions/:id/fork-herdr` | admin | `{hsession?, target?, show?}` | a copy of it in a new herdr workspace |
| `POST /api/sessions/:id/release` | admin |  | closes its pane; not while it works |
| `POST /api/sessions/:id/open-herdr` | admin |  | brings its pane to the front |
| `GET /api/keep` | admin |  | every saved choice, and how each long run is doing |
| `GET /api/working` | user |  | the ids of the sessions a turn writes now |
| `GET /api/session-states` | user |  | every live session: `need` (waits for you), `work` or `idle` |

### Teams

A workspace is a team and its members (bots). The one with the id `local` is this computer.

| route | who | takes | does |
|---|---|---|---|
| `GET /api/workspaces` | user |  | the workspaces |
| `GET /api/workspaces/:ws` | user |  | one, with its members |
| `DELETE /api/workspaces/:ws` | admin |  | forgets it; folders and chats stay |
| `POST /api/workspaces/new` | admin | `{name}` | an empty one |
| `POST /api/workspaces/import` | admin | `{type, path, name?, team?, workspace?, save?}` | a charter, a team file or an OpenBot export. The same source again brings its changes in and says them in `changes` ([charter/README.md](../charter/README.md)) |
| `POST /api/workspaces/check` | admin | `{path}` | what is wrong with such a file, line by line; changes nothing |
| `POST /api/workspaces/:ws/add` | admin | `{cwd, name?, title?, soul?, engine?, model?}` | a folder that is there already becomes a member |
| `PUT /api/workspaces/:ws/bots/:bot` | admin | `{name?, title?, soul?, engine?, model?, cwd?, aliases?, mainSession?}` | changes a member |
| `POST /api/workspaces/:ws/bots/:bot/trust` | admin |  | says yes to "trust this folder?" in a member's pane; neither thClaws nor omp asks it |
| `* /api/workspaces/:ws/:what` | admin |  | GET `live`: who is awake. POST `wake-all`, `sleep-all`, `start`, `room-in`, `room-out` |
| `* /api/workspaces/:ws/bots/:bot/:act` | admin |  | POST `wake` or `sleep`: one member |
| `GET /api/workspaces/:ws/charter` | admin |  | the charter's files, its last commit and what the checker says |
| `GET /api/workspaces/:ws/charter/file` | admin |  | the team file, as a download |
| `POST /api/workspaces/:ws/charter/members` | admin | `{name, role?, engine?, model?, soul?, body?}` | a new member: a commit on a branch of the charter, and in the team at once |
| `POST /api/bots` | admin | `{name, title?, soul?, engine?, model?, cwd?, workspace?}` | a new member with a folder of its own |
| `POST /api/bots/identities` | admin | a list | names, icons and colours of these members |
| `GET /api/bots/icon` | admin | `?key=&folder=` | a member's picture |
| `PUT /api/bots/icon` | admin | the image as the body, `?key=&folder=&scope=` | sets it |
| `DELETE /api/bots/icon` | admin | `?key=&folder=&scope=` | takes it away |
| `GET /api/teams` | admin | `?path=&live=` | the teams in a charter |
| `GET /api/bot-memory` | admin | `?ws=&bot=&limit=` | one line for each talk people had with this member |
| `DELETE /api/bot-memory` | admin | `?ws=&bot=` | makes the member forget them; the chats stay |
| `POST /api/local/status` | admin | `{members}` | asked by another computer's team page: which of these members run here |
| `POST /api/local/:act` | admin | `{name?, cwd?, session?}` | asked by another computer: wakes one member here, or puts it to sleep |

### Rooms and tasks

Answers come later: ask again, or listen to `rooms.changed` and `tasks.changed` in [`/api/events`](#what-changes-as-it-changes).

| route | who | takes | does |
|---|---|---|---|
| `GET /api/rooms` | admin | `?workspace=` | the rooms, with their last message |
| `POST /api/rooms` | admin | `{workspace, members, name?}` | one member is a direct chat, more are a group |
| `GET /api/rooms/:id` | admin |  | one, with every message |
| `PUT /api/rooms/:id` | admin | `{name?, members?}` | changes it |
| `POST /api/rooms/:id/messages` | admin | `{text, from?}` | says something. Who is @mentioned answers, else every member in turn; a member's own @mention hands the word on, six times at most. A member with one talk open in a herdr pane of its own folder is asked there |
| `GET /api/tasks` | admin | `?workspace=` | the tasks |
| `GET /api/tasks/stats` | admin | `?workspace=` | how many are to do, doing, done, failed |
| `POST /api/tasks` | admin | `{workspace, bot, title, detail?, by?, run?}` | a job for one member; `run: true` starts it now |
| `GET /api/tasks/:id` | admin |  | one, with its `result` |
| `PUT /api/tasks/:id` | admin | `{title?, detail?, bot?, status?}` | changes one that is not running |
| `POST /api/tasks/:id/run` | admin |  | starts it, or starts it again: typed into the member's talk when one is open in a herdr pane of its own folder, else one turn in a session of its own |

### The hub

A member with worktrees is a tree: its main checkout and the others. These talk to all of it.

| route | who | takes | does |
|---|---|---|---|
| `GET /api/orchestra/tree` | admin | `?ws=&bot=` | every checkout with its branch, git state, session and who writes it |
| `POST /api/orchestra/send` | admin | `{ws, bot, to?, text, replyTo?, from?}` | a line to `main`, to `all` or to one session: typed into its pane when it is open, else a turn |
| `POST /api/orchestra/reply` | admin | `{session, text}` | an answer into a session, after the turn that runs there (15 minutes at most) |
| `POST /api/orchestra/sync` | admin | `{ws, bot, ask?, minutes?}` | asks every worktree for a report and gives them to `main` |
| `GET /api/orchestra/sync/:id` | admin |  | the reports so far |
| `POST /api/orchestra/sync/:id/report` | admin | `{session, text}` | a report from a session in a pane |

### The brain

The notes in a member's folder (`ψ/`), searched inside the server.

| route | who | takes | does |
|---|---|---|---|
| `GET /api/brain` | admin | `?cwd=` | is it built, is recall on, how many notes are new |
| `PUT /api/brain` | admin | `{cwd, on}` | recall on or off |
| `POST /api/brain/build` | admin | `{cwd, name?, title?}` | builds it; with `?stream=1` its log line by line, as NDJSON |
| `POST /api/brain/build/stop` | admin | `{cwd}` | stops a build; the brain from before stays |
| `POST /api/brain/search` | admin | `{cwd, q, k?}` | `{hits, ms}` |
| `GET /api/brain/overview` | admin | `?cwd=` | counts, days and topics |
| `GET /api/brain/graph` | admin | `?cwd=` | points and links for the picture |
| `GET /api/brain/node` | admin | `?cwd=&i=` | one note of it |

### herdr and other machines

[herdr](https://herdr.dev) keeps terminals open. Without it these answer with empty lists.

| route | who | takes | does |
|---|---|---|---|
| `GET /api/herdr` | admin | `?fresh=` | the sessions that are open in panes |
| `GET /api/herdr/layout` | admin | `?session=&cwd=&fresh=` | this computer's herdr: workspaces and agents |
| `GET /api/herdr/map` | admin | `?fresh=` | the same with other machines |
| `GET /api/herdr/targets` | admin | `?session=&fresh=` | where a session could be opened, best first |
| `POST /api/herdr/show` | admin | `{hsession?, workspace?, pane?}` | brings a pane to the front |
| `POST /api/herdr/move` | admin | `{sessionIds, workspace?}` | closes their panes, so they go on in the chat; none that works |
| `GET /api/spaces` | admin |  | every herdr space: checkout, branch, panes, memory |
| `GET /api/agents` | admin | `?minutes=&stalledMin=&staleHours=&sdk=` | every agent on this computer, with a flag when it is stuck |
| `GET /api/machines` | admin |  | this computer and the others, with their agents |
| `GET /api/machines/:machine/pane/:pane` | admin | `?lines=` | the last lines of a pane |
| `GET /api/peer` | admin | `?machine=` | the address of the server that runs that machine |
| `GET /api/peers` | admin |  | the servers found on your tailnet |
| `GET /api/term` | admin | `?session=&cwd=&model=&args=&auth=&pane=` | a WebSocket with a terminal: the session in its engine's own program, or a herdr pane |

### Settings, engines and plugins

| route | who | takes | does |
|---|---|---|---|
| `GET /api/info` | user |  | machine, version, default engine, folders; `container: true` when it runs in one |
| `GET /api/config` | admin |  | the settings |
| `PUT /api/config` | admin | the whole object | saves them; fields it does not know, or with a bad value, are left out |
| `GET /api/prefs` | admin |  | pins, hidden sessions, and each folder's engine, model and permission |
| `PUT /api/prefs` | admin | the fields that change | saves them |
| `GET /api/engines` | admin |  | the engines, the default one first, and whether each is `ready` |
| `PUT /api/engines/:id` | admin | `on` | switches an engine off or on, thClaws and omp too. One that is off refuses turns and terminals (409), its chats stay readable; the default engine cannot go off (409) |
| `GET /api/engines/:id/models` | admin |  | the models of one, as `provider/id`: Z.ai's, then those of the model services it can ask |
| `GET /api/model-choice` | admin | `?cwd=&session=` | which model answers the next message in this chat (`now`), whether it was chosen for this bot, and the others it could be |
| `PUT /api/model-choice` | admin | `cwd`, `session?`, `model?` | chooses the model for all chats of this bot on this engine; without `model` it is again what it would be by itself |
| `GET /api/model-services` | admin | `?again=1` | where models besides Z.ai's are asked: each service's `state` (`ready`, `no-list`, `no-key`, `refused`, `away`), what it `offers`, and the file its key belongs in (`keyFile`, `keyHow`); never a key. `again` asks every one anew |
| `PUT /api/model-services/:id` | admin | `name`, `wire`, `baseUrl`, `models?`, `shared?` | adds one or changes it. `wire` is `chat` (as OpenAI, vLLM, llama.cpp and Ollama talk) or `messages` (as Anthropic does); `baseUrl` is https, or http inside your own network; no `models` means all it names itself; `shared` opens it to invited people |
| `DELETE /api/model-services/:id` | admin |  | takes one away; its chats stay |
| `GET /api/models` | user | `?cwd=&auth=` | the default engine's models |
| `GET /api/omp/models` | admin |  | omp's models |
| `GET /api/auth` | admin | `?cwd=` | which keys a turn in this folder could run on: names, never a value |
| `GET /api/pool` | admin |  | the engine of a turn that names none |
| `GET /api/pool/omp` | admin |  | omp's host: busy or not, and its sessions |
| `POST /api/pool/release` | admin | `{sessions}` | lets the engines go of these sessions |
| `GET /api/plugin-library` | admin |  | the plugins: switch, settings, state, log |
| `PUT /api/plugin-library/:id` | admin | `{on?, settings?}` | switches one, changes its settings |
| `POST /api/plugin-library/:id/action/:action` | admin |  | presses one of its buttons |
| `GET /api/plugins` | admin |  | the maw plugins this server may run (`PURRBOT_PLUGINS`) |
| `POST /api/plugins/:name` | admin | `{args}` | runs one |
| `GET /api/repos` | admin |  | the repositories under ghq's folder |
| `GET /api/where` | admin | `?cwd=` | branch and worktree of a folder; `cwd` may stand there several times |

### People and signing in

| route | who | takes | does |
|---|---|---|---|
| `GET /api/me` | user |  | who am I, and my role |
| `POST /api/me/password` | user | `{current?, password, revokeTokens?}` | a new password; my other browsers are signed out |
| `GET /api/me/tokens` | user |  | my API tokens: names and dates |
| `POST /api/me/tokens` | user | `{name}` | a new one; it is shown this once |
| `DELETE /api/me/tokens/:id` | user |  | ends one |
| `GET /api/me/passkeys` | user |  | my passkeys |
| `POST /api/me/passkeys/options` | user |  | begins adding one |
| `POST /api/me/passkeys/verify` | user | `{name?, credential}` | adds it |
| `DELETE /api/me/passkeys/:id` | user |  | takes one away |
| `POST /api/auth/login` | public | `{login, password}` | signs in with a cookie |
| `POST /api/auth/invite` | public | `{token, password}` | sets the first password, from an invite link |
| `POST /api/auth/logout` | public |  | signs this browser out |
| `POST /api/auth/passkey/options` | public |  | begins a sign-in with a passkey |
| `POST /api/auth/passkey/verify` | public | `{id, response}` | signs in with it |
| `GET /api/auth/signin/:id` | public |  | to a sign-in plugin's provider (Google) |
| `GET /api/auth/signin/:id/callback` | public | `?code=&state=&error=` | and back |
| `GET /api/users` | admin |  | everybody, who waits for approval first |
| `POST /api/users/invite` | admin | `{login, name?, role?}` | a link, good once and for seven days; for somebody who is there it resets the password |
| `PUT /api/users/:id` | admin | `{role?, status?, name?}` | approves, blocks, changes the role |
| `DELETE /api/users/:id` | admin |  | removes a person; their chats stay, for admins |
| `GET /api/users/settings` | admin |  | the permission mode of people with role user |
| `PUT /api/users/settings` | admin | `{userPermission}` | `default` (ask) or `acceptEdits` |
| `GET /api/users/signin` | admin |  | the sign-in mode, and who a sign-in plugin makes admin |
| `PUT /api/users/signin` | admin | `{mode?, admins?}` | changes them; refused (409) when it would lock you out |
| `GET /api/roles` | admin |  | every route and who may call it |
| `GET /api/pair` | admin |  | the link and QR code for a phone |
| `POST /api/pair` | admin | `{renew?}` | the pairing token; `renew` makes a new one, and every paired device has to pair again |
| `GET /api/audit` | admin | `?limit=` | who did what, newest first |

### Data, the debug log, MCP

| route | who | takes | does |
|---|---|---|---|
| `GET /api/events` | user |  | what changes, as it changes ([below](#what-changes-as-it-changes)) |
| `GET /api/data` | admin |  | what the server keeps, where, and how big it is |
| `GET /api/data/export` | admin |  | workspaces, members, rooms and tasks in one JSON file; chats are not in it |
| `POST /api/data/import` | admin | the file | adds what is missing here; changes nothing that is there |
| `POST /api/reset` | admin | `{workspaces?, prefs?, uploads?}` | moves these to a dated backup folder; chats stay |
| `GET /api/debug` | admin | `?session=` | the debug log, as Server-Sent Events |
| `POST /api/debug/client` | admin | `{kind, session?, data?}` | a line from the page |
| `GET /api/debug/routes` | admin |  | how long each route took, slowest first |
| `GET /api/debug/handlers` | admin |  | the same without the checks in front |
| `POST /otel/v1/*signal` | admin |  | OpenTelemetry (JSON) into the debug log |
| `* /mcp` | user |  | the MCP server ([below](#mcp)) |
| `GET /openapi` | admin |  | the routes with their fields, as a page to try them on |
| `GET /openapi/json` | admin |  | the same as an OpenAPI 3.1 document |

## From a program

[`sdk/`](../sdk/README.md) is a typed client in TypeScript, with every request and answer; [the command line](cli.md) is made with it.

```ts
import { Purr } from "./sdk";
const purr = new Purr(); // PURRBOT_URL and PURRBOT_TOKEN, else http://127.0.0.1:4747
for await (const e of purr.turn({ prompt: "hi", cwd: "/home/purr/garden" })) if (e.type === "delta") process.stdout.write(e.text);
```
