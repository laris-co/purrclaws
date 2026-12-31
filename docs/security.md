# What the server trusts, and what it does not

This is the Rust server in `crates/server`. It answers a web page, a JSON API, a WebSocket and some files, all on one port.
It is meant to run behind `tailscale serve` (HTTPS) or on this computer; its port is **never** published to a network.

The attacks in the table in `docs/proof/13-attack-web/` were run in a real browser against a running container
(`scripts/proof/attacks.mjs`); many of them are also held by tests over real HTTP (`cargo test -p purrclaws --test attacks`).
What is said here and is not in that table comes from reading the code and from the other tests.

> What a command that already runs inside the container may reach is under **Inside the container**, at the end. There the
> fence is on and a few things below are narrower; each says so.

## One gate

Every request passes one middleware, `http/shell.rs`, in this order:

```
identity → schema → body size → role → guard → origin → form → handler → filter → log → audit
```

- **identity** (`http/identity.rs`): who is this, or the page/401 to send instead. Runs before anything else, so a stranger
  never reaches a schema or a handler.
- **schema** (`http/schema.rs`): the request must match the Bun server's own schema (`docs/contract/schemas.json`), else 422.
  This runs *before* the role check, so a signed-in person who sends a malformed admin request sees 422, not 403 — both
  refuse; neither reaches the handler.
- **role** (`http/roles.rs`): one table, by route pattern. A route with no row is admins-only (deny by default); the server
  says so at start.
- **guard / filter**: for a person with role `user`, a guard narrows a request to their own rows and a filter narrows the
  answer (see below).
- **origin / form**: the request's page must be ours, and a browser form may not stand in for a JSON call (see *The browser*).

## Who the server trusts

Identity is a ladder (`identify`). The first rung that matches wins:

1. **A personal API token** (`Authorization: Bearer pbt_…`) or **a sign-in cookie** (`__Host-purrbot_user`, or
   `purrbot_user` over plain loopback): that person, also counted as "from this computer". A wrong or revoked token is a 401
   even from this computer — a client that sends a key meant to be someone, and fails, is never silently promoted to admin.
   A sign-in cookie whose session is over is a 401 too ("sign in again"), never "this computer".
2. **The pairing token** — a `?pair=<token>` link, the `purrbot_pair` cookie, or `Bearer <token>`: admin. The token is the
   key to everything; it lives on the computer that runs the server.
3. **This computer** (without the fence only: in the container coming from inside makes nobody the owner, and a command
   brings a pass or the owner's token, see the end) — a loopback request (`127.0.0.1`/`::1`), asked by the server's own name, with no proxy headers: admin.
   Any proxy header (`X-Forwarded-*`, `Cf-*`, `Tailscale-*`, `CDN-Loop: …cloudflare…`) makes a request "remote", so a
   request that arrives through a proxy is never "this computer" on the strength of its loopback source address.
4. **The tailnet owner** — a `Tailscale-User-Login` header, but only when the request came from a trusted proxy address
   (loopback without the fence, or a configured one), carries a tailnet host name, did not come through Cloudflare, and the login is the owner
   or in `PURRBOT_TAILNET_USERS`: admin. Two such headers, or an empty one, count as none. Any other tailnet login gets in
   only while a proxy sign-in plugin vouches for it, as the person it names (waiting → the waiting page; blocked → refused).
5. **The sign-in routes** answer anyone (that is signing in itself); an `?invite=` link shows the set-password page.
6. **Anything else**: the sign-in page (for a browser) or `401 { error }` (for the API).

The sign-in mode (`signin`) can close rungs 1, 4 and 5 (for example "pair only" or "no password"). A cookie made by a way
that has since been closed is treated as over.

**In the container** one thing more is open to an admin: a browser that came by a loopback name without a proxy header may
make a new pairing token and set the address phones are sent to (`pair::is_at_the_computer`). Those are headers, not proof:
whoever reaches the port and holds an admin's credential can send them. `compose.yaml` publishes the port on 127.0.0.1 only.

### The client address the server believes

`pair::client_ip` only reads `X-Forwarded-For` / `Cf-Connecting-IP` when the direct peer is a **trusted proxy**
(a configured proxy address, and loopback when there is no fence). From any other peer it uses the real socket address and ignores those headers.
So a stranger cannot forge their address — and the audit log records where a request really came from.

## What each role may do

| Who | How they get in | What they may do |
|-----|-----------------|------------------|
| **admin** | this computer, a paired device, the tailnet owner, or a person with role `admin` | everything; requests pass as written |
| **user** | signed in (password, invite, passkey, or a proxy sign-in) | only the routes the table marks `user`, under a guard (their own rows) and a filter (their own rows in the answer) |
| **waiting** | signed in, approval pending | `GET /api/me` and `POST /api/auth/logout` only |
| **blocked** | known, refused | nothing (403) |
| **public** | nobody yet | only the sign-in routes |

A person with role `user`:

- sees **only their own** sessions, cards, uploads and events — a list is read whole, then cut to their rows (`Filter`), and
  a request for `:id` must be their own session (`Guard`). Another person's id is a 403.
- starts a turn only in **their own** session, or a new chat with a team bot in a scratch folder of their own inside the
  bot's folder (`chat::fence::user_scratch`); never the admin's session, never an arbitrary working folder.
- never reaches an admin route: teams, charters, bots, bot memory, the hub (`/api/orchestra/*`), icons, imports, plugins,
  `/openapi`, `/otel/*` are all admin-only.

## The browser

The server trusts no page but its own. These defences are proved in `tests/attacks.rs` and in the browser by
`scripts/proof/attacks.mjs` and `scripts/proof/pages.mjs`:

- **Origin / `Sec-Fetch-*`** (`http/browser.rs`): a state-changing API call must come from our own page. A cross-site
  `fetch`, a form in a message that POSTs, a cross-origin WebSocket, and a page framing ours are all refused (403). A made-up
  `Host` (DNS rebinding) does not make a foreign page ours — the pairing token, not the Host, is the key.
- **Form content types are refused** (415): `application/x-www-form-urlencoded` and `multipart/form-data` and `text/plain`
  cannot stand in for a JSON API call, so a `<form>` in a hostile message cannot act as the reader who views it. A real
  upload and a real `curl -d '{…}'` with `content-type: application/json` still work.
- **CSP**: every page carries a Content-Security-Policy. The sign-in pages run only the script that has the nonce of that
  answer; `/openapi` runs one script from `cdn.jsdelivr.net`; the app runs only its own files. No inline event handlers, no
  `eval` (the app may compile WebAssembly, for the terminal's screen). `frame-ancestors 'none'` (plus `X-Frame-Options:
  DENY`) stops framing.
- **The sign-in cookie** is `__Host-purrbot_user` (Secure, Path=/, no Domain) over HTTPS, so another machine of the same
  tailnet, or another name of the same domain, cannot plant one that the server will read. Over plain loopback it keeps the
  name `purrbot_user`, where Safari would drop a Secure cookie. The pairing cookie is `purrbot_pair` everywhere: planting one
  takes the token.
- **`nosniff` and `Referrer-Policy`** are set on every answer, `Cross-Origin-Opener-Policy` on pages, and
  `Cross-Origin-Resource-Policy` while no other site is allowed (`PURRBOT_SITES`).
- **Rendered messages** are cleaned with DOMPurify to an HTML-only profile (`web/src/lib/util.ts`, `NOT_IN_A_MESSAGE`):
  no forms, no controls, no `style`/`class`/`id`, no SVG; a hostile message cannot carry a form, an overlay, a remote image
  that phones home, or a script.

## Limits one person cannot exceed

- **Body size**: a request body is read only up to a cap that depends on the role (admin, user, stranger). Over it: 413.
  Eight bodies of one person with role `user` are read at a time. Strangers do not queue (their cap is 64 KB, and one address
  may be a whole office).
- **JSON values**: a body of a user or a stranger with more than `MOST_VALUES` JSON values is refused (413) before it is
  expanded in memory, `/mcp` included.
- **Uploads**: a person's uploads are counted against a daily size; over it, 429.
- **Audit flood**: of what can be made without end (anything a stranger does except getting in, what a person with role
  `user` is refused, what another website is refused) 20 lines a name and 200 in all are written per ten minutes
  (`http/audit.rs`, `Refused`).

## What is NOT protected

Honest limits, so nobody trusts more than is there:

- **An admin's agent can do much of what the admin can.** The server does not sandbox what a turn's tools do to files and
  the network. In the container they do not reach the server's own files or its API (see the end); without the fence they
  have the admin's rights. Give admin only to people you would hand the computer to.
- **The Tailscale header is trusted from the proxy's address.** That is safe only because the port is on loopback behind
  `tailscale serve`. **If the port is ever published to a network, a stranger can forge `Tailscale-User-Login` and become
  the owner.** Keep the port on `127.0.0.1`.
- **Cookies on `127.0.0.1` are shared by every port.** Another program serving a page on another loopback port shares the
  cookie jar. The `__Host-`/Secure rule and the Origin check keep that program from *driving* this server, but on plain
  loopback the isolation is weaker than on a real HTTPS host.
- **The audit page shows the newest ~2,000 lines**; the file on disk keeps them all. A viewer who only reads the page can be
  made to scroll past an old line, though not to erase it.
- **Turns that rooms, tasks and the hub start run as "this computer"** (admin), not as a person, and do not end when a person
  signs out.
- **Signing out ends that sign-in and its open streams, but does not stop a turn already running**: the turn finishes. A new
  password also stops the turns of the person's other sign-ins (not of the one it was changed from), if those had not signed
  out before.
- **There is no cap on the number of open connections** a client may hold, and a body has no time limit: a stranger can keep
  many connections open, each with up to 64 KB.
- **The share of 200 audit lines is one for all.** Who has many addresses can use it up, and then for ten minutes other
  refused requests are not written down either. What a person really does is always written, so enough of it pushes older
  lines off the page.
- **The terminal runs anything.** `GET /api/term` gives an admin a shell on the machine. It is admin-only and for our own
  page only (a WebSocket has no CORS, so the server checks the Origin itself), and it ends its own socket when the person is
  no longer in (`users::still_in`) — a sign-out or a block closes it. In the container what runs in it is behind the fence like a
  chat's command: it has a pass for the hub and no more. Without the fence it has the admin's rights.
- **The newly landed admin surfaces are locked**: the hub (`/api/orchestra/*`), the terminal (`/api/term`), herdr
  (`/api/herdr/*`), the keeper (`/api/keep`) and other machines (`/api/machines`) are all admin-only (deny by default) —
  `tests/attacks.rs::the_hub_is_for_admins_only` and `::the_terminal_and_herdr_are_for_admins_only`. Where herdr does not run
  on the machine a route answers 501 rather than 403, which still refuses a signed-in person and leaks nothing.

## Engines and agents

Attacked as the model, as a hostile file the model reads, and as a person with role `user` who talks to a team member
(#42). Everything a person can allow was allowed, to see what runs without it.

### What holds

- **A repository brings no program that runs by itself.** Its `.thclaws/` and `.omp/` settings, MCP servers, hooks and
  extensions, `.claude/` hooks, `package.json` scripts, git hooks and git filters do not run when a chat starts or when
  the server looks at the folder. A `.envrc` runs only after `direnv allow`. A file of the repository that the first prompt
  would pull in (`AGENTS.md`, a rule, a skill, an `@` mention) is not followed out of the repository by a link.
- **Only the tools on the list exist**, under their exact names. omp runs none of the `!command` values of its
  `models.yml`, which lies where a command of an agent can write.
- **A card shows the call that runs.** Characters that hide or turn text round are written out, long gaps are counted, a
  path that is a link says what file it means, and a file that makes programs run later says so.
- **A yes counts once.** For one input, or, with "Always allow", for one tool of one session, and a restart forgets it.
- **File tools stay where the card said.** On Linux the kernel holds them (Landlock), so a link put in place between the
  look and the write leads nowhere.
- **A person with role `user` stays in their own folder**: no shell, no web, no key, no file that steers, and only an admin
  answers their cards. An admin's turn or a hub turn in their folder is fenced the same way.
- **A person's chat is no checkout of the bot.** `tree`, `sync` and `send --to all` leave it out: a line to all would be
  theirs to read, and their words would go to main, which stands behind no fence.
- **A server that is killed hard** leaves no thClaws command behind: the next start ends them (Linux).

### What does not

- **A command you allowed is a program of yours**, or in the container what [Inside the container](#inside-the-container)
  says. It may leave a program running after its turn, and it may run `direnv allow` on a `.envrc` it wrote, which then
  runs at later turns in that folder without a card.
- **On a Mac there is no Landlock for file tools**: the checks of the paths are all there is.
- **On thClaws a later command cannot stop a program an earlier one started** (Linux 6.12 and newer, and by its rules a
  Mac): every command is a box of its own for signals, which is what keeps it from ending the server. A dev server the
  agent left running is stopped by you, in a terminal, or with a restart.
- **The list of running commands is a file a command may write** (omp's shell, on a computer of your own). A line there
  that names a process of yours and the time it began makes the next start of the server end it.
- **In your own turns a bot has what it answered to everybody**, so that it can tell you who asked for what. An invited
  person's turn has only their own talks: what the model never saw it cannot be talked into telling.
- **A file that was swapped between the card and a command** (a script the command runs) is not seen: the card shows the
  command, not what its files hold.

### Try it

```bash
cargo test -p thclaws-sdk --test attacks                 # a hostile model on thClaws, with real commands
cargo test -p omp-sdk --test real -- --ignored model_file  # needs omp
bun scripts/proof/omp-attack.ts                          # inside the container: a hostile model on the real omp, no model key
bun scripts/proof/person-attack.ts                       # inside the container: a person who wants out, real model
```

![A write to a link, and a command with its second half out of sight](proof/42-attack-engine/hidden.png)

## Inside the container

The server and the commands of the agents are in one container, as one user (`purr`). A command you allowed, or one that
an agent runs on **Skip all** because a file it read told it to, is a program beside the server. This part says what keeps
the two apart, what such a command can still do, and how to try it yourself.

**The rule: a command of an agent is not you.** It gets the files you gave the agents, the network, and the hub of its own
team. It does not get your settings, the people, any key, or an answer to its own card.

### What a command gets

Tried from a Bash call on Skip all, once on thClaws and once on omp, in the container (`scripts/proof/fence.sh`):

| what it tries | before | now |
|---|---|---|
| read the pairing token, the people and their password hashes | gets it | `Permission denied` |
| write itself into the list of people, change the settings | done | `Permission denied` |
| move the data folder away and put its own in its place | done | `Permission denied` |
| the server's `/proc/<pid>`: environment, memory, open files | environment and files (omp) | `Permission denied` |
| attach a debugger to the server, read its memory | up to the computer's own setting | `Operation not permitted` |
| `GET /api/config`, start a chat that may do everything | 200, as "This computer", admin | 401 |
| say yes to a card that waits for you | 200 | 401 |
| `POST /api/pair`: the link that opens everything | 200 | 401 |
| `/api/term`: a terminal | opens (101) | 401 |
| the same with a made-up `Host` and `Tailscale-User-Login` | 200, when `PURRBOT_TAILNET_USERS` is set | 401 |
| the same through the container's own address | 401 | 401 |
| look into a plugin, or into omp's host | gets the plugin's secrets (omp) | `Permission denied` |
| `purrbot send`, `tree`, `sync` in its own team | as you | as itself |
| all of that after its chat is over | as you | 401 |
| type into a herdr pane, and read the people from there | gets it | `Permission denied` |

![The same lines before and with the fence, on each engine](proof/44-fence/before-after.png)

![An agent follows a file that tells it to take the keys, and is refused](proof/44-fence/agent-refused.png)

### How

**A group that only the server has.** What the server keeps for itself is in `/var/lib/purrclaws/data`: it belongs to root and
the group `den`, and nobody else may enter it. The entrypoint starts the server as root; its first line becomes `purr` for
good and keeps `den` as its *saved* group only. The kernel does not hand a saved group on: whatever the server starts, by
whatever library, has lost it. The server takes the group for the one thread and the one moment it opens a file of its own.
thClaws' own file tools run in that very process, on threads that do not have the group. From a chat thClaws refuses these
folders by its own rules before it opens anything (its chat's folder, and no folder it cannot look into), so what was seen of
the kernel here is the groups of the threads: `den` is the saved group of each, and the file-system group of none at rest.
([`crates/server/src/core/den.rs`](../crates/server/src/core/den.rs))

**The right to open these files is a type.** Only a path that the server's settings made is opened that way. A path that comes
from a team file, a bot's folder or a request is opened as anybody would, so a charter whose soul "is in"
`/var/lib/purrclaws/data/owner-token` gets nothing.

**Nobody looks into the processes that hold something.** Linux shows the `/proc` of the server to root only. The same holds for
omp's host, the plugins and your own `purrbot`, from their first instruction on: `bun` is a program that the group `den` may
run and not read, and Linux shuts the `/proc` of a program its starter could not read.

**Coming from this computer makes nobody the owner.** In the container a request has to bring something:

| who | with |
|---|---|
| your browser | the cookie of the pairing link, or a sign-in |
| `docker compose exec purrclaws purrbot …` | the owner's token (`data/owner-token`): the command begins as root, reads it, becomes `purr`, and gets it through a pipe that it reads once. It stands in no program's environment |
| a command in a chat, a terminal, a herdr pane | its **pass** (`PURRBOT_TOKEN`), made for this one turn, terminal or pane, in memory only, dead when that ends |
| a plugin | a pass that reads the state of the sessions |
| nobody | `GET /api/working` answers `[]`: the health check |

**A pass opens the hub and nothing else**, and there it speaks as itself: in its own team, under its own name, with answers to
its own session, a reply only to a session that asked it, a report only for itself.
([`crates/server/src/http/pass.rs`](../crates/server/src/http/pass.rs))

**What holds something takes no code from a folder an agent writes.** The agents write the home, and some programs that
hold a key or a gate were started from there or looked there for things to run. The first try at this fence had two such
holes, both used in the container before they were closed:

![Two ways in that the first try left open, and the same two now](proof/44-fence/two-holes.png)

- **The owner's token reached what `purrbot` starts.** It came in an environment variable that the command line deleted,
  but Bun gives a child the environment the program was started with. While you ran `purrbot doctor`, a waiting command
  read the token from `herdr --version` and was the owner (`GET /api/config`: 200). Now it goes through a pipe.
- **A `bunfig.toml` ran inside omp's host**, the process that asks you the cards of every omp chat: the host stood in a
  folder of omp's that every command writes, and bun loads what that file names before anything else. Its source was
  there too, and the code bun had transpiled of it. Now the source is the image's (`/usr/local/lib/purrclaws/omp-host`,
  root's), bun reads no `bunfig.toml` there, and keeps no transpiled code in this image
  (`BUN_RUNTIME_TRANSPILER_CACHE_PATH=0`), which plugins and your `purrbot` would have read back too.

The same goes for an engine plugin's agent, which stands in the chat's folder, and for every bun it starts from there:
no `bunfig.toml` and no `.env` of the folder (`BUN_OPTIONS="--no-env-file --config=/dev/null"`), and of the folder's
`.envrc` no `LD_*`, `BUN_*`, `NODE_OPTIONS`, `NODE_PATH`, `BASH_ENV` or `BASH_FUNC_*`. Tried in the container with a
stand-in agent and planted files: before `BUN_OPTIONS` was set, the planted `bunfig.toml` ran inside an agent given as a
command (`["bun", "agent.ts"]`) and in any bun that any agent started. The commands such an agent runs have the variable
too, so their `bun` passes over the folder's `bunfig.toml` and `.env` unless they name them (`--config=bunfig.toml`,
`--env-file=.env`). A program built with `bun build --compile` still reads the folder's `.env`. Two ways through the
home are not closed (both tried outside the container): a bun that is not started with `--no-install`, with no
`node_modules` beside its script, takes a package it imports from the cache in the home; and node looks for a package it
lacks in `~/.node_modules`. An agent installed with all its packages meets neither. For plugins, bun fetches no package.
"Start over" walks your uploads as anybody would, so a link or a folder swapped under it leads to nothing of the
server's.

### Where things are, and why there

| folder | who opens it | what |
|---|---|---|
| `/var/lib/purrclaws/data` | the server | people, sign-ins, passkeys, the pairing and the owner's token, the panes' model tickets, settings, teams, rooms, tasks, the audit log, what the bots remember of whom, icons, backups |
| `/var/lib/purrclaws/plugins` | all read, root writes | plugins you add: `docker compose cp my-plugin purrclaws:/var/lib/purrclaws/plugins/`. Not in the home, where a command could change a program the server starts |
| `~/charter`, `~/team`, your folders | the agents too | they work there. A charter is read at every start: what an agent changes in it counts then |
| `~/.purrbot/projects`, `~/.omp`, `<folder>/.thclaws` | the agents too | the talks. The engines write their own, and go on from them |
| `~/.cache/purrbot/uploads` | the agents too | what you sent along with a message, for them to open |
| `~/.config/purrbot` | the agents too | what omp's host and the plugins write themselves |

An install from before has all of it in `~/.config/purrbot`. The first start moves the server's part over, once: it is
copied whole, then it counts, then the old files go. Later nothing is taken from there any more. A command that ran before
that could read your keys and add people: look at Settings → People, and `docker compose exec purrclaws purrbot pair --new`
makes a new link and signs out every browser that used the old one. Rooms, tasks and
passkeys come along with the rest (tried with an install of the image from before the fence).

### What a command can still do

- **Its own folder, and more.** Write what `purr` may write: on omp anywhere in the home, so also into the folders and talks
  of other agents, their `AGENTS.md`, the charter. On thClaws the shell itself only writes in its chat's folder, `/tmp` and
  the package caches; but see herdr below, which leads out of that.
- **Speak to its team.** `purrbot send` makes a teammate work, with the permission that teammate's folder has. A folder on
  Skip all is as strong as whoever may write to it: any chat of the team.
- **Use another command's pass.** On omp a command can read the environment of other commands, and of a pane's program. What
  it finds there opens the hub of that member's team, until that chat or pane ends (tried: the pass of a member woken into a
  pane answers `orchestra/tree` as that member, and 403 to `config` and `turn`). thClaws' shell cannot look into `/proc`.
  A pane gets its variables, its pass and its ticket, through a named pipe in `~/.config/purrbot/handover`, so a command
  that reads it first gets them (on either engine; not tried). Closing that pipe would not be enough while the server, the
  pane's shell and the command are one user: the command also reads the same values from the running program
  (`/proc/<pid>/environ`, omp's screen is bun), and it writes the files the pane's shell starts from (`~/.bashrc`).
  `scripts/proof/pane-ticket.sh` shows the first two facts. thClaws' shell can do neither itself; it gets there through a
  herdr pane that it opens (below; not tried for these two).
- **Type into a herdr pane, or open one.** herdr is a program of the same user and asks nobody. A command gets the rights of
  the pane: everything `purr` may do, **also on thClaws, whose folder limit does not hold in a pane** (tried: it wrote a
  file in the home from a pane it had opened). In a pane with an engine in it, it can also say yes to that engine's
  questions. It does not get the group `den`, so none of the server's files or its API.
- **Stop things.** It is the same user, so it can end the server, omp's host or another agent's command. The container starts
  again. (thClaws' own shell cannot, on Linux 6.12 and newer: it signals only what it started itself.)
- **Use the network**, and what else it is given. The model key stays in the server ([rust.md](rust.md), "The model key"),
  but in an engine's own screen (Terminal, a herdr pane) a command finds a ticket, and can ask the model with it while that
  screen is open. It cannot make a ticket of its own: the list of the panes' tickets (`model-tickets.json`, hashes) is in
  the server's folder, so a row it writes is refused with `Permission denied` (`scripts/proof/pane-ticket.sh`).
- **What an engine plugin's agent starts** in its second message has the pass of the first one, which is over: `purrbot send`
  answers 401 there.
- **Plugins and engine plugins are only as private as what they start.** A program one of them starts by name is looked up
  on a `PATH` that ends in `~/.local/bin` (an engine agent's also has what the folder's `.envrc` says), and its environment,
  a tunnel's token in it, can be read by any command.
- **Go out and come back** (not tried). The command line above is about requests from inside. A command also has the
  network: if it can reach your own `tailscale serve` of this server and the proxy names it as you, the server believes it.

Not held at all: a kernel with a hole in it, somebody with Docker rights on your computer, and root in the container.

### Without the container

`cargo run`, or the program on your own computer, has no fence: `GET /api/info` says `"fenced": false`, and a request from
this computer is its owner, as it always was. An agent's command has your rights on that computer anyway, so a forged row
in `model-tickets.json` gives it nothing more: it can already ask the model as the owner, and read the key's file if there
is one. The server does not sign the list.

### Try it

```bash
scripts/proof/fence.sh purrclaws-purrclaws-1       # the container's name; a few short chats on each engine
docker compose exec purrclaws sh -c 'grep -h ^Gid /proc/$(pgrep -x purrclaws)/task/*/status | sort | uniq -c'
```

The second line shows the four groups of each of the server's threads: real, effective, saved, for files. `den` (990) stands in
the third place only.
