# Security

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
| the same with a made-up `Host` and `Tailscale-User-Login` | 200, when `PURRBOT_TAILNET_USERS` is set | 401 |
| the same through the container's own address | 401 | 401 |
| look into a plugin, or into omp's host | gets the plugin's secrets (omp) | `Permission denied` |
| `purrbot send`, `tree`, `sync` in its own team | as you | as itself |
| all of that after its chat is over | as you | 401 |

### How

**A group that only the server has.** What the server keeps for itself is in `/var/lib/purrclaws/data`: it belongs to root and
the group `den`, and nobody else may enter it. The entrypoint starts the server as root; its first line becomes `purr` for
good and keeps `den` as its *saved* group only. The kernel does not hand a saved group on: whatever the server starts, by
whatever library, has lost it. The server takes the group for the one thread and the one moment it opens a file of its own.
thClaws' own file tools run in that very process, on other threads, and are refused like a command.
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
| `docker compose exec purrclaws purrbot …` | the owner's token (`data/owner-token`): the command begins as root, reads it, and becomes `purr` before it runs |
| a command in a chat, a terminal, a herdr pane | its **pass** (`PURRBOT_TOKEN`), made for this one turn, terminal or pane, in memory only, dead when that ends |
| a plugin | a pass that reads the state of the sessions |
| nobody | `GET /api/working` answers `[]`: the health check |

**A pass opens the hub and nothing else**, and there it speaks as itself: in its own team, under its own name, with answers to
its own session, a reply only to a session that asked it, a report only for itself.
([`crates/server/src/http/pass.rs`](../crates/server/src/http/pass.rs))

### Where things are, and why there

| folder | who opens it | what |
|---|---|---|
| `/var/lib/purrclaws/data` | the server | people, sign-ins, passkeys, the pairing and the owner's token, settings, teams, rooms, tasks, the audit log, what the bots remember of whom, icons, backups |
| `/var/lib/purrclaws/plugins` | all read, root writes | plugins you add: `docker compose cp my-plugin purrclaws:/var/lib/purrclaws/plugins/`. Not in the home, where a command could change a program the server starts |
| `~/charter`, `~/team`, your folders | the agents too | they work there. A charter is read at every start: what an agent changes in it counts then |
| `~/.purrbot/projects`, `~/.omp`, `<folder>/.thclaws` | the agents too | the talks. The engines write their own, and go on from them |
| `~/.cache/purrbot/uploads` | the agents too | what you sent along with a message, for them to open |
| `~/.config/purrbot` | the agents too | what omp's host and the plugins write themselves |

An install from before has all of it in `~/.config/purrbot`. The first start moves the server's part over, once: it is
copied whole, then it counts, then the old files go. Later nothing is taken from there any more. A command that ran before
that could read your keys and add people: look at Settings → People, and `docker compose exec purrclaws purrbot pair --new`
makes a new link and signs out every browser that used the old one.

### What a command can still do

- **Its own folder, and more.** Write what `purr` may write: on omp anywhere in the home, so also into the folders and talks
  of other agents, their `AGENTS.md`, the charter. On thClaws only in its chat's folder, `/tmp` and the package caches.
- **Speak to its team.** `purrbot send` makes a teammate work, with the permission that teammate's folder has. A folder on
  Skip all is as strong as whoever may write to it: any chat of the team.
- **Use another command's pass.** On omp a command can read the environment of other commands, and of a pane's program. What
  it finds there opens the hub of that member's team, until that chat ends.
- **Type into a herdr pane.** herdr is a program of the same user and asks nobody. It gains the pane's own rights: that
  program's pass, and a yes to the questions of the engine that runs in it. It does not gain the server.
- **Stop things.** It is the same user, so it can end the server, omp's host or another agent's command. The container starts
  again.
- **Use the network**, and what else it is given: the model key is
  [another matter](https://github.com/laris-co/purrclaws/issues/52).
- **What an engine plugin's agent starts** in its second message has the pass of the first one, which is over: `purrbot send`
  answers 401 there.

Not held at all: a kernel with a hole in it, somebody with Docker rights on your computer, and root in the container.

### Without the container

`cargo run`, or the program on your own computer, has no fence: `GET /api/info` says `"fenced": false`, and a request from
this computer is its owner, as it always was. An agent's command has your rights on that computer anyway.

### Try it

```bash
scripts/proof/fence.sh purrclaws-purrclaws-1       # the container's name; two short chats on each engine
docker compose exec purrclaws sh -c 'grep -h ^Gid /proc/$(pgrep -x purrclaws)/task/*/status | sort | uniq -c'
```

The second line shows the four groups of each of the server's threads: real, effective, saved, for files. `den` (990) stands in
the third place only.
