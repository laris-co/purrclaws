# The Rust backend

The server in `crates/server` answers the same routes as the Bun one in `server/`, with the same JSON, for the same web page
and the same files on disk. The Bun code stays the specification until every route is ported.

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

## Plugins

A plugin is a folder with a `plugin.json` and a TypeScript program (`plugins/README.md`); `host/manager.rs` runs each one that
is on with `bun`, found on the PATH, and talks to it in JSON lines. Without bun the plugin says so in Settings > Plugins.
An engine plugin brings an agent that speaks ACP: while the plugin runs, `engines/acp.rs` is in the list of engines under
its id. An engine plugin may not be named like an engine that is built in, so `plugins/thclaws`, which the Bun server
needs, is no plugin here. Plugins, their agents and maw plugins start without the server's model keys (`env::clean`): one that
needs a key names a `pass` entry in its settings. The tests of the plugin host start real plugins, so they need bun too.

## Which key a turn runs on

`core/env.rs` decides it. `env::for_turn(&app, &cwd, &Auth::parse(…))` gives the variables of the folder's `.envrc` (through
direnv, only when it is allowed), and apart from them the turn's own GLM key when there is one: `ZAI_API_KEY` in that
`.envrc`, or a provider from Settings on Z.ai whose key is in `pass`. No key of its own means the server's. `TurnEnv::give`
puts both into the engine's `Turn` and refuses (409) when that engine cannot run on another key (`Engine::takes_key`). A model
key is never in `Turn::env`: the commands an agent runs could print it. GET /api/auth offers only what an engine here takes, so
Claude logins from team files are not in it.

## Programs that embed thClaws

thClaws runs shell commands in a kernel sandbox (Landlock) by starting the program it lives in again, with `__confine` as
the first argument. `main` must call `thclaws_sdk::maybe_handle_confine_subcommand()` before anything else. Without it every
shell command would start a second server.

## Teams

A team comes from a team file, an OpenBot import, a charter (`PURRBOT_CHARTER`, read at every start) or by hand
(`workspaces/`). `gix` does the git work: "Add a member" makes a commit on a branch of its own straight from the objects, so
the charter's checkout is never touched, no hook runs, no commit is signed and nothing is pushed. Folder trust: neither thClaws nor omp asks "trust
this folder?" in a terminal, so the button never types into a pane.

The first start copies a charter that is no repository to `~/charter`. The copy is made in `.purrclaws-part` inside that folder
and moves up when it is whole, so a server stopped half way finishes on its next start. Whatever somebody else wrote (a team
file, a `bot.json`) is read with `files::read_small`: a plain file of a sane size, never a pipe. Every change of a workspace
holds `Teams::one_writer`.

## Working on it

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
PURRBOT_DATA_DIR=/tmp/purr PURRCLAWS_FAKE_ENGINE=1 cargo run -p purrclaws      # http://127.0.0.1:4747, a scripted engine
```
