# purrclaws: notes for coding agents

purrclaws is a fork of [purrbot](https://github.com/nat-build-with-oracle/purrbot) with two things changed underneath: chats run
on thClaws and omp (both on GLM) and never on Claude Code, and the server is written in Rust. The web page is purrbot's.

Read [`docs/rust.md`](docs/rust.md) before you change the server: how a request goes through, and what each part promises.

## Where things are

| folder | what |
|---|---|
| `crates/engine` | what an engine is: a `Turn` goes in, `Event`s come out. No engine in it but a scripted one for tests |
| `crates/thclaws-sdk`, `crates/omp-sdk`, `crates/herdr-sdk` | thClaws inside the server; omp through its own SDK; herdr through its socket |
| `crates/server` | the server, `purrclaws` |
| `web/` | the page: React, built by Vite into `dist/` |
| `charter/` | the team a new install opens with |
| `plugins/` | plugins: TypeScript programs that the server starts with bun |
| `bin/`, `sdk/` | the command line and the client library it uses, in TypeScript ([`docs/cli.md`](docs/cli.md)) |
| `apps/ios` | the native app for iPhone and iPad, in SwiftUI |
| `Dockerfile`, `compose.yaml`, `docker/` | the image and how it starts |
| `server/`, `server.ts` | **the old server, on Bun. It is not what runs any more: it is the specification** (below) |
| `test/contract/`, `scripts/contract/` | what the old server answered, and the tool that asks |
| `docs/proof/`, `scripts/proof/` | the pictures of the pull requests, and the scripts that took them |

Names from before: the data folder, the environment variables and the command are still called `purrbot` in places
(`PURRBOT_PORT`, `purrbot help`). That is on purpose: a new name would lose people's settings and chats.

## Build, test, run

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                                       # needs bun on the PATH: some tests start real plugins
bun scripts/steady.ts                                        # all of it 20 times beside busy loops; after a change to what waits

bun install && bunx tsc --noEmit -p . && bun --bun vite build
bun test test/web                                            # CI (.github/workflows/ci.yml) has the whole list
bun test test/bin test/sdk test/maw                          # the command line; some of it needs the server built above

PURRBOT_DATA_DIR=/tmp/purr PURRCLAWS_FAKE_ENGINE=1 cargo run -p purrclaws      # http://127.0.0.1:4747; pick the engine "Fake" under a chat
```

bun has to be 1.4.5 or newer. Use the scripted engine wherever the model is not the point: it costs nothing and says the same
each time. The server's tests over HTTP are one program, `crates/server/tests/all/`: a new file needs its line in `main.rs`
(`cargo test -p purrclaws --test all rooms::` runs one part). Wait for the thing a test expects, not for a time
([`docs/rust.md`](docs/rust.md#tests)). Tests get a home folder of their own (`App::for_test()`, `test/preload.ts`); never let one touch the real one.

## The contract: the old server says what is right

The Rust server answers the same routes with the same JSON as the Bun one: names, nesting, null or missing, the order of lists,
error texts, status codes. That is recorded, so it can be asked (with git, bun and the real omp installed; the model is a script, no key is needed):

```bash
cargo build -p purrclaws
bun scripts/contract check --brief ./target/debug/purrclaws                 # everything, some seconds
bun scripts/contract check --brief --group rooms ./target/debug/purrclaws   # one part
```

- Nothing may differ and nothing may be missing. A difference that is better than the old answer goes into
  `test/contract/allowed.json` with its reason. Never change a recorded answer to make a check pass.
- To know what a route should do, read it in `server/`. A bug you find there is fixed in the Rust server and named in the pull
  request.
- A new route needs a row in the role table (`crates/server/src/http/roles.rs`; without one it is for admins only) and one in
  [`docs/api.md`](docs/api.md). A test compares the two.
- Who changes `server/` or `plugins/` runs `bun scripts/contract record` and looks at what changed in `test/contract/golden`.

[`docs/contract/README.md`](docs/contract/README.md) has the rest.

## How we write code

- **A library or a socket, not a process.** `gix` instead of `git`, herdr's socket instead of the `herdr` command, tailscaled's
  socket instead of `tailscale`. Where a program really has to run (a terminal, a plugin), one comment line says so.
- No `unwrap()` on anything that comes from outside. No `unsafe`. Slow work, a walk over files for instance, goes into
  `spawn_blocking`.
- No Claude Code: no engine, no login, no `~/.claude`. Where the old code says Claude Code, say thClaws or omp.
- **Every error says what to do next**, best as a command that can be copied, with the real values in it.
- A model key is never in an answer, a log, a command line or the environment of a command that an agent runs. A program that
  has to call the model gets a ticket and asks this server.
- In the container a command of an agent must not reach what is the server's: a file of ours is a `DenPath`, a program that
  holds something of ours starts with `den::private` ([`docs/rust.md`](docs/rust.md#the-fence-data-commands-passes), [`docs/security.md`](docs/security.md)).
- Comments say why, in plain words. Tests stand beside the code.

## Finding code

Two questions, two tools. *Where is this defined, and who calls it?* A language server knows: Serena over MCP
(`find_symbol`, `find_referencing_symbols`; `.serena/project.yml` is in the repo) or your editor's. *Where does this text stand?*
`rg` knows, also in strings, JSON and the words of the page. When it matters, ask both: what only one of them found is usually the
finding. Register Serena for this repository only, never for every session on the machine:

```bash
claude mcp add --scope local serena -- serena start-mcp-server --context=claude-code --project-from-cwd
```

## From a branch to main

1. A branch, or a worktree under `wt/` (git ignores it).
2. fmt, clippy, tests, the contract. `git fetch && git merge origin/main`, and once more.
3. A pull request: `Closes #n` or `Part of #n`, what it does in two or three plain sentences, what you checked with real numbers,
   what does not work or was not tested.
4. **At least one picture that shows it working**, in `docs/proof/<issue>-<slug>/`: PNG, at most four, each under 500 KB, taken from the
   running app. Look at every one yourself before you use it. Embed it with the commit in its address, so it outlives the branch:
   `https://raw.githubusercontent.com/laris-co/purrclaws/<full sha>/docs/proof/…`

   ```bash
   scripts/proof/run.sh <container> scripts/proof/<scenario>.mjs docs/proof/<issue>-<slug>     # a browser, in the container's network
   ```
5. CI of the last commit is green and there is no conflict: merge your own, `gh pr merge <n> --squash --delete-branch`. Never
   somebody else's, never with `--admin`, and never `[skip ci]` in a commit, a title or a merge: CI costs this public repository
   nothing. When the pull request asks for a second pair of eyes, that one merges.
6. Pull main, remove the worktree, tell those who wait for it.

Deploying, restarting a server that somebody uses, and posting outside this repository need the owner's yes: merging your own
pull request does not give it.

Never by force: no `git push --force` (nor `--force-with-lease`), no amended or rebased commit once it is pushed, no
`git reset --hard` or `git clean` over work that is not yours. A mistake gets a new commit.

## This repository is public

- No machine names, tailnet names, addresses, home folders or e-mails of real people, in code, tests, pictures or commit
  messages. Write `<machine>.<tailnet>.ts.net`. What was pushed once stays readable.
- No keys, not even old ones. The model key is a file (`secrets/glm_key`), which git ignores.
- Look at `git status` before you add; scratch files belong into `.tmp/`.

## Addresses

The server listens on `127.0.0.1`, with `tailscale serve` in front of it for other devices. Never bind `0.0.0.0` instead; the
container does, because its port is published on 127.0.0.1 only. An address that you give to somebody, in a message, a report or
a config, is the tailnet name (`https://<machine>.<tailnet>.ts.net[:port]`), never `localhost` or `127.0.0.1`: those work only
on the computer that serves. (The README's `127.0.0.1` is for the person who installs, at that computer.)

## Taking something away

Something old that is left lying in the way gets read as if it were true. So retiring a file, a route or a script is one change
with three steps:

1. **Nothing points at it any more** (`rg -n '<name>'`).
2. **There is a way back, and you tried it.** For a file in git that is the commit it was in last. What is not in git is moved to
   `~/.tombstones/purrbot/`; the only copy of a thing is never removed.
3. **Its successor has a name**, or it says `nothing` and why.

Then one row at the end of [`docs/RETIRED.md`](docs/RETIRED.md). Rows are only added, never changed.

Before a step you are afraid of (a delete, a migration), count what could be lost and prove the way back with a command you ran
today. If you cannot, do that first.
