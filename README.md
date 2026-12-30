# purrclaws

A web page for your own AI agents: chat with them, give them a team, rooms and tasks, open their terminals. They run on
[thClaws](https://github.com/thClaws/thClaws) or [omp](https://github.com/can1357/oh-my-pi), both on GLM with one
[Z.ai](https://z.ai) key. All of it is one container on your own computer: the page, the server, the engines, and the
files the agents work on. It opens with a team of five cats; [`charter/`](charter/README.md) says who they are and how to
make it your own team.

## Install

You need Docker 28 or newer with `docker compose` (before 28, other computers on your network
[can reach](https://docs.docker.com/engine/network/port-publishing/) a port meant for this one only), and a Z.ai API key.
Tested on Linux, x86-64 and ARM; not yet on a Mac, where it runs [without a container](#without-a-container).

1. Get it:

   ```bash
   git clone https://github.com/laris-co/purrclaws.git && cd purrclaws
   ```

2. Give it the key: run this, paste the key, press Enter, then Ctrl-D. It goes into a file only you can read, not into
   your shell's history.

   ```bash
   (umask 077; cat > secrets/glm_key)
   ```

3. Build and start it. The first time it downloads about 1 GB and compiles the server and thClaws: 7 to 10 minutes with
   four processors, and it needs 4 GB of free memory. After that only what changed is compiled again.

   ```bash
   docker compose up -d --build --wait
   ```

4. Print the link and open it in a browser on this computer:

   ```bash
   docker compose logs | grep pair= | tail -1
   ```

The link signs that browser in for a year; from then on <http://127.0.0.1:4747> is enough. Treat the link like a
password: whoever opens it is the admin. This makes a new one, prints it, and signs out every browser that used the old
one (so does **New code** on the page **Pair a phone**, and that keeps the browser you press it in signed in):

```bash
docker compose exec purrclaws purrbot pair --new
```

For a server without a screen, open an `ssh -L 4747:127.0.0.1:4747 <server>` first, then the link on your own computer.
Every setting, the port too, goes into a file `.env`: [`.env.example`](.env.example) lists them.

| When you see | Do |
|---|---|
| `bind source path does not exist: …/secrets/glm_key` | there is no key yet: step 2, then step 3 |
| `port is already allocated`, `address already in use` | put `PURRCLAWS_PORT=4750` in `.env`, then step 3 |
| a chat that answers `401` or `no API key found` | the key is wrong or empty: step 2 again, then `docker compose restart` |
| "Sign in" in the browser | step 4 prints the link again |
| the build ends with `signal: 9, SIGKILL` or `cannot allocate memory` | give Docker more memory, or compile one thing at a time: `docker compose build --build-arg JOBS=1`, then step 3 |
| anything else | `docker compose logs` |

## Without a container

The Rust server also runs as a plain program, on Linux and on a Mac. It then lives in your own home folder, and what
the agents run, runs as you: the container's walls are gone (see [What the agents can reach](#what-the-agents-can-reach)).

You need git, a C compiler (`sudo apt install build-essential`; on a Mac `xcode-select --install`), [Rust](https://rustup.rs)
1.88 or newer, [bun](https://bun.sh) 1.4.5 or newer (it builds the page and runs omp and the plugins), and a Z.ai API key.

```bash
git clone https://github.com/laris-co/purrclaws.git && cd purrclaws
(umask 077; cat > secrets/glm_key)                          # paste the key, press Enter, then Ctrl-D
bun install --frozen-lockfile && bun --bun vite build       # the page, into dist/
bun add -g @oh-my-pi/pi-coding-agent@19.9.0                 # only for omp; thClaws is in the server
PURRBOT_CHARTER=$PWD/charter cargo run --release -p purrclaws
```

Then open <http://127.0.0.1:4747> on this computer: it knows you are its owner, there is no link to sign in with. Start it
in this folder, where the page, the plugins and `secrets/glm_key` are, or name the folder in `PURRCLAWS_ROOT` and the
key's file in `PURRCLAWS_GLM_KEY_FILE`. The first build compiles thClaws too and takes some minutes. Leave
`PURRBOT_CHARTER` out to begin without the five cats; with it their files go to `~/charter` and `~/team`.
`PURRBOT_PORT=4750` moves it to another port. Ctrl-C stops it.

It keeps its things in `~/.config/purrbot`, `~/.purrbot` and `~/.cache/purrbot`, the same folders purrbot uses. To try
it apart from everything else, give it a home of its own: `HOME=/tmp/purr-home` before the last command, with the
built program (`target/release/purrclaws`) in place of `cargo run`, which needs your real home.

## From a phone

purrclaws listens on this computer only (127.0.0.1). Other devices come through
[`tailscale serve`](https://tailscale.com/kb/1312/serve), which brings HTTPS and says who is asking. **Settings → Pair a
phone** shows the way: one command to run on this computer, a field for the address it prints, then a QR code for the phone.

Without a code for each device: tell purrclaws who you are, in `.env`, and run `docker compose up -d`. Then open the address
on the phone.

```bash
PURRBOT_TAILNET_USERS=you@example.com                     # your tailscale login: gets in directly, as admin
PURRBOT_PAIR_BASE=https://<machine>.<tailnet>.ts.net      # the address tailscale serve printed, instead of the field
```

Another login on your tailnet sees a waiting page until you approve it in Settings →
People. Approve it as admin: a person with the role user cannot chat in purrclaws yet.

## Files, updates, backup

The agents live in the container's home folder, `/home/purr`, which is a Docker volume: the chats and the team (its charter
is `/home/purr/charter`) outlive the container. So do your settings, the people and the keys, in a second volume that the
agents cannot open. To let them work in a folder of this computer, name it in a `compose.override.yaml` beside
`compose.yaml` and run `docker compose up -d` (they read and write there as user id 1000):

```yaml
services:
  purrclaws:
    volumes:
      - ~/Code/my-project:/home/purr/my-project
```

Update. The image it had before stays on the disk, 0.9 GB, until `docker image prune`:

```bash
git pull && docker compose up -d --build --wait
```

Back up everything into one file, which holds your sign-ins, so only you may read it:

```bash
docker compose stop; (umask 077; docker compose run --rm -T purrclaws backup > purrclaws.tgz < /dev/null); docker compose up -d --wait
```

Put it back, here or in a new clone on another computer (after steps 1 and 2):

```bash
docker compose stop; docker compose run --rm -T --cap-add FOWNER purrclaws restore < purrclaws.tgz; docker compose up -d --wait
```

Uninstall, with every chat and file in it:

```bash
docker compose down --volumes --rmi local
```

## What the agents can reach

- The server and the agents run as an ordinary user (id 1000) with no capabilities, at most 4 GB of memory and 2048
  processes, and cannot gain rights. They can use the network.
- thClaws' shell can write only in its chat's folder, in `/tmp` and in the package caches (Landlock, a Linux kernel
  feature; the log says so when the kernel has none). A chat for which you pick no folder runs in the home folder, and may
  write in all of it: give each project a folder of its own.
- Without a container thClaws' shell has the same fence, on a Mac through the system's own (`sandbox-exec`). On Linux a
  chat whose folder holds the key's file can read it there (this repository, or your home folder when you pick none):
  Landlock cannot close one file in an open folder. On a Mac that file stays closed, and `open` starts nothing; but
  there every program can read what your other programs were started with, so never put a key in a variable such as
  `ZAI_API_KEY=… cargo run`.
- omp has no such fence: it asks first, unless you choose Skip all, and what it then runs can write anywhere in
  `/home/purr`.
- A command of an agent is not you: it cannot read your settings, the people or the pairing link, ask purrclaws for what the
  page can do, or say yes to its own card. It can speak to the other agents of its team, which work with their own
  permissions. [docs/security.md](docs/security.md#inside-the-container) says how, and what is left. What holds in any
  case is the container: only what you mount into it, and the network, are in reach.
- The key is not in the image, the container's settings or the logs. In the container, with the Rust server, no command of
  an agent can read it either: only the server has it, and it passes the engines' calls to Z.ai on. In an engine's own screen
  (Terminal, herdr) a command finds a ticket instead: with it, it can ask the model while that screen is open, and nothing
  else ([docs/rust.md](docs/rust.md), "The model key"). Without a container the key's file is yours, and a command you allow
  may read it. The old server (`SERVER=bun`) gives both engines the key, and a command can read it there.

---

# purrbot

purrclaws is a fork of purrbot. What follows is purrbot's README, kept until each part is rewritten for purrclaws; where
it says Claude Code, purrclaws has thClaws and omp.

A web chat for Claude Code, built on the Claude Agent SDK. Web first; a desktop shell can come later.

purrbot drives the full `query()` loop of `@anthropic-ai/claude-agent-sdk`, the same way OpenBot does: one long-lived
query per session fed by a streaming input queue, host tools as in-process MCP servers, and tool approvals that wait
for a click in the browser. The older cc-chat-ui ran each turn through `claude -p`; purrbot does not.

## Run (v0.1, plain)

```bash
bun install
bun server.ts                 # http://127.0.0.1:4747, uses the SDK's bundled claude and its login
scripts/start-glm.sh          # same, with Claude Code pointed at Z.ai glm-5.4 (key from pass)
PURRBOT_CLAUDE=$(command -v claude) bun server.ts   # use another claude binary
```

v0.1 is plain on purpose: one `query()` per turn, no background sessions.
- **List**: `GET /api/sessions?dir=&limit=` -> `listSessions()`
- **Load**: `GET /api/sessions/<id>` -> `getSessionMessages()`
- **Start / continue**: `POST /api/turn {prompt, cwd, sessionId?}` -> `query()` with `resume` when `sessionId` is set;
  the answer streams back as NDJSON (`init`, `delta`, `assistant`, `user`, `result`, `error`)
- Tools that need a permission prompt are denied for now (no `canUseTool` yet); the result line names them.

## CLI

The `purrbot` command (`bin/purrbot.ts`, the package's bin) drives a running server from a terminal or from another
agent (`PURRBOT_URL`, default `http://127.0.0.1:4747`):

```bash
purrbot help              # every command, grouped; purrbot help <cmd> for one
purrbot doctor            # read-only check: server, version, data, claude, herdr, peers
purrbot ask ./repo "what changed today?" --dry
purrbot oc ls             # any purrbot-<name> on PATH runs as purrbot <name> (here Oracle Chat's oc)
```

`--json` gives machine output; exits are 0 ok, 1 error, 2 usage, 3 a turn that gave up on an API error (`ask`). The CLI section of `docs/api.md` has the rest.

With no server, `ask` and `talk` still reach a sleeping oracle: `--direct` (or the automatic fallback when the server
does not answer; `--no-direct` turns it off) runs `claude -p --resume <id>` in the folder from the CLI itself, on the
folder's newest session that no herdr pane holds, with the folder's `.envrc` through direnv. `purrbot-lite`
(`bin/purrbot-lite.ts`, 127.0.0.1:4749 or `PURRBOT_LITE_PORT`) is the same turn as a tiny server with only
`GET /api/info` and `POST /api/turn`: `PURRBOT_URL=http://127.0.0.1:4749 purrbot ask neo "..."`.

`maw purr` is the same CLI as a maw plugin (`maw plugin install nat-build-with-oracle/purrbot`; `maw/README.md`). Both
reach the server only through the purr SDK (`sdk/`), a typed client of the HTTP API that any program can use
(`sdk/README.md`).

## The team that comes with it

[`charter/`](charter/README.md) is a team charter: five cats with one job each, three on thClaws and two on omp. With
`PURRBOT_CHARTER=<this repo>/charter` the first start copies it to `~/charter`, a git repository of its own, makes each
member a home in `~/team/<name>` with its soul as `AGENTS.md`, and the page opens on the team. Change it there and
restart, or press **Read it again** on the Team page; what somebody changed in the app stays.

## Plugins

Extra pieces run beside purrbot, each in its own process, on and off in Settings → Plugins or with `purrbot plugins`:
[`mqtt`](plugins/mqtt/README.md) publishes what every session is doing to a broker, and
[`cloudflare-tunnel`](plugins/cloudflare-tunnel/README.md) gives this purrbot a public https address. A plugin is a
folder with a `plugin.json`; [`plugins/README.md`](plugins/README.md) says how to write one.

## Bot icons

A bot's face comes from, in order:

1. `<bot folder>/.purrbot/bot.json` in the repo itself, e.g. `{"name": "Nexus", "icon": "icon.png"}` with
   `.purrbot/icon.png` beside it. It travels with git, so every computer sees it after a commit, and an agent can
   set its own icon by writing these two files. The icon path must stay inside `.purrbot/`.
2. This computer only: `~/.config/purrbot/prefs.json` (`bots[<key>].icon`, file under `~/.config/purrbot/icons/`).
3. Otherwise the automatic cat, coloured per bot.

The bot page's **Icon** button sets or removes either one.

## Planned screens

| screen | what it does | SDK call |
|---|---|---|
| Cats (session list) | every Claude Code session on this machine, newest first: title, folder, last message, live or asleep | `listSessions()`, `getSessionInfo()` |
| New kitten | pick a folder and a model, start a session | `query({ prompt: queue, options: { cwd, model, sessionId } })` |
| Chat | streamed text and thinking, tool calls, results, cost | `includePartialMessages: true`, `SDKMessage` stream |
| Approve | Allow once / Always / Deny when a tool needs a yes | `canUseTool` resolves when the browser answers |
| Resume | open an asleep session and keep talking | `options.resume = sessionId`, `getSessionMessages()` for history |
| Stop | stop the turn in flight | `query.interrupt()` |

## Shape

```
 browser (React)  <-- WebSocket -->  purrbot server (Bun)  <-- stdio stream-json -->  claude (Claude Code CLI)
   Cats / Chat / Approve               one Query per open session                       spawned by the Agent SDK
                                       AsyncQueue<SDKUserMessage> in
                                       SDKMessage out -> ws events
                                       canUseTool -> ws "approve?" -> wait
                                       createSdkMcpServer("purrbot") host tools
```

## Rules

- Serve on 127.0.0.1 (or a tailscale address). No public listener.
- Pin the SDK version (`0.3.309` today) and the `claude` binary it runs; show both in the UI.
- `env` passed to `query()` replaces the child environment; build it on purpose, never pass secrets to the browser.
- Model access: your own Claude Code login on your own machine, an API key, or a gateway such as Z.ai GLM
  (`ANTHROPIC_BASE_URL` + `ANTHROPIC_AUTH_TOKEN`).
- purrbot's own files live in `~/.config/purrbot`, and every path to them comes from `server/core/datadir.ts`
  (`PURRBOT_DATA_DIR` moves them). `bun test` points that at a fresh temp folder before any test loads
  (`bunfig.toml` → `test/preload.ts`), so tests never touch this machine's settings. A second server for testing
  still gets its own `HOME` (`HOME=/tmp/purr-test-home bun server.ts`), so it also has its own `~/.claude`: the
  session locks are in the data folder, and two servers that share transcripts must share them.

## Study notes

The design follows a read of OpenBot 0.80.0 `src/backend/claude-client.ts` and the SDK 0.3.309 type declarations.
The notes live in the nexus-oracle vault (`ψ/learn/anthropics/claude-agent-sdk-typescript/2026-11-28/`).

## License

The Claude Agent SDK is proprietary (© Anthropic PBC, used under Anthropic's legal agreements); purrbot depends on it
and does not copy its code.
