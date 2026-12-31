# purrclaws

**English** · [ภาษาไทย](README.th.md)

purrclaws is a web page, and an app for iPhone and iPad, for your own AI agents: talk to them, give them rooms and tasks, open
their terminals, from your desk or from your phone. The agents run on [thClaws](https://github.com/thClaws/thClaws) or [omp](https://github.com/can1357/oh-my-pi),
both on the model GLM, with one key from [Z.ai](https://z.ai). Everything else stays on your computer, in one container.

![The team page: five cats, each with a job and an engine](docs/proof/13-docs/team.png)

## Install

You need Docker 28 or newer with `docker compose` (before 28, other computers on your network
[can reach](https://docs.docker.com/engine/network/port-publishing/) a port meant for this one only), and an API key from Z.ai.
Tested on Linux, x86-64 and ARM; not yet with Docker on a Mac, where it runs [without a container](#without-a-container).

```bash
git clone https://github.com/laris-co/purrclaws.git && cd purrclaws
(umask 077; cat > secrets/glm_key)              # paste the key, press Enter, then Ctrl-D
docker compose up -d --build --wait             # the first time compiles: about 10 minutes, 4 GB of memory
docker compose logs | grep pair= | tail -1      # the link: open it in a browser on this computer
```

The link signs that browser in for a year. After that <http://127.0.0.1:4747> is enough. Treat the link like a password:
whoever opens it is an admin. This makes a new one, prints it, and signs out every browser that used the old one:

```bash
docker compose exec purrclaws purrbot pair --new
```

On a server without a screen, first run `ssh -L 4747:127.0.0.1:4747 <server>` on your own computer, then open the link there.

| When you see | Do |
|---|---|
| `bind source path does not exist: …/secrets/glm_key` | the second command, then the third |
| `port is already allocated`, `address already in use` | `echo PURRCLAWS_PORT=4750 >> .env`, then the third command again |
| a chat that answers `401` or `no API key found` | the key is wrong or empty: the second command, then `docker compose restart` |
| "Sign in" in the browser | `docker compose exec purrclaws purrbot pair` prints a link that works; open it there |
| the build ends with `signal: 9, SIGKILL` or `cannot allocate memory` | give Docker more memory, or compile one thing at a time: `docker compose build --build-arg JOBS=1`, then the third command again |
| anything else | `docker compose logs` |

Every setting is in [`.env.example`](.env.example): copy the lines you want into a file `.env` and run
`docker compose up -d`.

A second purrclaws on the same computer needs a name and a port of its own in its `.env` **before** its first `up`:
`COMPOSE_PROJECT_NAME=purrclaws-two` and `PURRCLAWS_PORT=4750`. Without the name, its `up` takes over the first one's
container and chats, and its `down --volumes` deletes them.

## First steps

1. The page opens on a team of five cats. Press **Siam**, then **New chat**, and write what you want done, in English or in Thai.
2. Before an agent changes a file or runs a command, a card asks you: **Allow**, **Always allow** or **Deny**. The bell says when one
   waits. How much it asks is up to you: the button **Ask me** under the chat.
3. **New chat** starts one in any folder. Give each project a folder of its own ([bring your own folders in](#your-files)).
4. **Workspaces → Rooms → New** makes a room with one cat or several. `@Korat` asks one of them; without a name, each answers.
5. **Workspaces → Tasks** gives a member a job and shows its result when it is done.
6. The switch **Chat | Terminal** at the top opens the same chat in the engine's own program, and back.

One small job on every screen it can be on. The arrows start at the button that was pressed:

[![One job: pick a cat, say what you want, press Allow when it asks, read the answer; then the same chat on an iPad, on an iPhone, and by voice](docs/flow.webp)](docs/flow.webp)

The page is there in Thai and in four looks: Settings → This browser.

## From a phone

purrclaws listens on this computer only. Other devices come through [Tailscale](https://tailscale.com), a private network of
your own machines; with it on both, go to **Settings → Pair a phone**. It shows one command to run on this computer, a
field for the address that command prints, and then a QR code for the phone. A phone that opened it once stays signed in, and "Add to Home Screen" makes it an app. 

The **app for iPhone and iPad** is all native: who is in the team and what each cat does, every chat, the tasks, the card that
asks before a command, two cats side by side, and talking instead of typing: it listens, sends when you pause, and reads the answer
aloud. It is not in the App Store: you build it with Xcode, [`apps/ios`](apps/ios/README.md) has the one command. It opens the same
address, or scans the same QR code.

To let your own Tailscale login in without a code, put these two lines into `.env` and run `docker compose up -d`:

```bash
PURRBOT_TAILNET_USERS=you@example.com                     # your Tailscale login: gets in as an admin
PURRBOT_PAIR_BASE=https://<machine>.<tailnet>.ts.net      # the address that tailscale serve printed
```

## People

Others can have an account of their own: **Settings → People** makes a link that lets them choose a password; they can add a
passkey. Without a Tailscale address (see [From a phone](#from-a-phone)) the link opens on this computer only. There are two roles:

- **admin** can do everything you can.
- **user** talks to the members of the team, and sees only their own chats. Their agent works in a folder of their own inside the
  member's, without a shell and without the network, and an admin says yes before it writes a file (unless you let it write
  there without asking: Settings → People).

Somebody else on your tailnet who opens the address waits until you approve them there. For [Google](plugins/signin-google/README.md)
there is a plugin.

## The team

| | job | engine |
|---|---|---|
| **Siam** สยาม | leads: splits the work, keeps everyone honest | thClaws |
| **Supha** ศุภา | builds | omp |
| **Korat** โคราช | reviews, and tries to break it | thClaws |
| **Manee** มณี | writes, in Thai and in English | thClaws |
| **Konja** โกนจา | keeps the machine healthy | omp |

They are Thailand's five old cat breeds, and a few YAML files in `~/charter`, a git repository in the container that is yours.
Change them there and press **Read it again** under **Live → Team**, press **Add a member** there, or import a team of your own:
[`charter/README.md`](charter/README.md).

## Engines and models

- **thClaws** runs inside the server and is the default. Its shell is confined to the chat's folder.
- **omp** runs beside it, in one process for all its chats, and asks before each command and each edit.

Both use GLM through your Z.ai key; without a choice it is `zai/glm-5.4`. Pick the engine and the model for one folder in the box
under a chat, for a member in its settings, for everything in Settings → Engines. A chat stays on the engine it began with.

thClaws can also answer on **models of other makers, or on a server of your own** (vLLM, llama.cpp, Ollama), and then needs no Z.ai
key: Settings → Engines → Model services, and [`docs/models.md`](docs/models.md).

A chat sleeps between two messages and costs nothing then. **Run in herdr** keeps a copy of one awake in a terminal of
[herdr](https://herdr.dev), and the page still shows it. After a restart of purrclaws or of the computer it is opened again
by itself within a few minutes, as a member set to run long is. Closing its pane in herdr, or setting its sleep to
**Ad hoc**, ends that.

More: plugins for [MQTT](plugins/mqtt/README.md) and a [Cloudflare tunnel](plugins/cloudflare-tunnel/README.md) (it needs `cloudflared`, which the image does not have), or
[your own](plugins/README.md); an [HTTP API](docs/api.md) with MCP.

## Command line

Everything the page does also works from a terminal, or from another agent: [`docs/cli.md`](docs/cli.md).

```bash
docker compose exec purrclaws purrclaws doctor            # can a message be answered here?
docker compose exec purrclaws purrclaws ask siam "hello"  # the answer streams
```

## Your files

The agents live in `/home/purr` in the container. That is a Docker volume: the chats and the team outlive the container. So do
your settings, the people and the keys, in a second volume that the agents cannot open. To let them work in a folder of this
computer, name it in a file `compose.override.yaml` beside `compose.yaml` and run `docker compose up -d`. They read and write
there as user id 1000:

```yaml
services:
  purrclaws:
    volumes:
      - ~/Code/my-project:/home/purr/my-project
```

### Update

```bash
git pull && docker compose up -d --build --wait
```

The image from before stays on the disk until `docker image prune`.

### Backup

Everything in one file. It holds your sign-ins, so only you may read it:

```bash
docker compose stop; (umask 077; docker compose run --rm -T purrclaws backup > purrclaws.tgz < /dev/null); docker compose up -d --wait
```

Put it back, here or in a new clone on another computer that has its key already:

```bash
docker compose stop; docker compose run --rm -T --cap-add FOWNER purrclaws restore < purrclaws.tgz; docker compose up -d --wait
```

### Uninstall

With every chat and file in it:

```bash
docker compose down --volumes --rmi local
```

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
MALLOC_ARENA_MAX=8 PURRBOT_CHARTER=$PWD/charter cargo run --release -p purrclaws
```

Then open <http://127.0.0.1:4747> on this computer: it knows you are its owner, there is no link to sign in with. Start it
in this folder, where the page, the plugins and `secrets/glm_key` are, or name the folder in `PURRCLAWS_ROOT` and the
key's file in `PURRCLAWS_GLM_KEY_FILE`. The first build compiles thClaws too and takes some minutes. Leave
`PURRBOT_CHARTER` out to begin without the five cats; with it their files go to `~/charter` and `~/team`.
`PURRBOT_PORT=4750` moves it to another port. Ctrl-C stops it. `MALLOC_ARENA_MAX=8` is for Linux, where it keeps the
server's memory low ([the numbers](docs/bench.md)); the container has it already.

It keeps its things in `~/.config/purrbot`, `~/.purrbot` and `~/.cache/purrbot`, the same folders purrbot uses. To try
it apart from everything else, give it a home of its own: `HOME=/tmp/purr-home` before the last command, with the
built program (`target/release/purrclaws`) in place of `cargo run`, which needs your real home.

## What the agents can reach

- The server and the agents run as an ordinary user (id 1000) with no capabilities, at most 4 GB of memory and 2048
  processes, and cannot gain rights. They can use the network. Besides the model, herdr asks herdr.dev for its newest
  rules for telling agents apart once it runs.
- thClaws' shell can write only in its chat's folder, in `/tmp` and in the package caches (Landlock, a Linux kernel
  feature; the log says so when the kernel has none). A chat for which you pick no folder runs in the home folder, and may
  write in all of it: give each project a folder of its own.
- Without a container thClaws' shell has the same fence, on a Mac through the system's own (`sandbox-exec`). On Linux a
  chat whose folder holds the key's file has no thClaws shell (this repository, or your home folder when you pick none):
  Landlock cannot close one file in an open folder. The file tools still work there, not on the keys. Pick another folder,
  or keep the key elsewhere (`PURRCLAWS_GLM_KEY_FILE`; the folder `keys` of other services' keys is looked for beside it, so move that too). On a Mac that file stays closed, and `open` starts nothing; but
  there every program can read what your other programs were started with, so never put a key in a variable such as
  `ZAI_API_KEY=… cargo run`.
- omp has no such fence: it asks first, unless you choose Skip all, and what it then runs can write anywhere in
  `/home/purr`.
- A command of an agent is not you: it cannot read your settings, the people or the pairing link, ask purrclaws for what the
  page can do, or say yes to its own card. It can speak to the other agents of its team, which work with their own
  permissions. [`docs/security.md`](docs/security.md#inside-the-container) says how, and what is left. What holds in any case
  is the container: only what you mount into it, and the network, are in reach.
- The key is not in the image, the container's settings or the logs. In the container no command of an agent can read it: only
  the server has it, and it passes the engines' calls on to Z.ai. In an engine's own screen (Terminal, herdr) a command finds
  a ticket instead: with it, it can ask the model while that screen is open, and nothing else
  ([`docs/rust.md`](docs/rust.md#the-model-key)). Without a container the key's file is yours, and a command you allow may
  read it. The old server (`SERVER=bun`) gives both engines the key, and a command can read it there.

## How it is built

```
 your screens              the container
┌──────────────┐  HTTP    ┌───────────────────────────────────────────────┐
│ the page     │ ───────▶ │ purrclaws, one program in Rust                │
│ React, web/  │ ◀─────── │   people, chats, teams, rooms, tasks          │       GLM
├──────────────┤  events  │   the model key: only this program has it ────┼────▶ api.z.ai
│ iPhone, iPad │          │   ├─ thClaws     a library inside it          │
│ apps/ios/    │ ◀──────▶ │   ├─ omp         one host, with its own SDK   │
└──────────────┘          │   ├─ herdr       its socket: terminals        │
 command line, MCP ─────▶ │   └─ plugins     a program for each           │
                          │ /home/purr: chats, folders, the team          │
                          └───────────────────────────────────────────────┘
```

The page and the ideas are [purrbot](https://github.com/nat-build-with-oracle/purrbot)'s, a web chat for Claude Code; the app's
screens are those of Oracle Desk in [OC Next](https://github.com/nat-build-with-oracle/oc-next). purrclaws has other engines and a
new server under them. purrbot's server, in TypeScript on Bun, is still in [`server/`](server): what it
answered is recorded, and the Rust one is [checked against it](docs/contract/README.md), route by route.
[`docs/rust.md`](docs/rust.md) explains the new one.

## Working on it

You need Rust 1.88 and bun 1.4.5, or newer.

```bash
bun install && bun --bun vite build                                          # the page, into dist/
PURRBOT_DATA_DIR=/tmp/purr PURRCLAWS_FAKE_ENGINE=1 cargo run -p purrclaws    # then pick the engine "Fake": no key, no cost
cargo test --workspace && bun test test/web                                  # the tests
```

[`AGENTS.md`](AGENTS.md) is for coding agents and says the same to people: where things are, the rules, how a change gets to
main. Every pull request shows a picture of what it does.

This repository has no license file yet.
