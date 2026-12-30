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

## The debug log and its call tree

`app.log.add("kind", session, json!({…}))` writes a line the page's bug button shows, at once. The kind's first word is its
filter there (`turn.start`, `herdr.move`). The log masks what looks like a secret (`core/debug.rs`: names of fields, shapes of
keys, and every value given to `app.log.hide`), but write names and sizes, not values.

Every request is a span. Work worth a line of its own under it: `app.log.traced("listSpaces()", json!({}), work).await`,
`tried` when it can fail, `traced_now` when it does not wait. What it calls nests by itself; a new task or a blocking thread
takes its place in the tree along: `let here = debug::here();`, then `here.within(work)` or `here.enter(|| …)`.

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

## Working on it

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
PURRBOT_DATA_DIR=/tmp/purr PURRCLAWS_FAKE_ENGINE=1 cargo run -p purrclaws      # http://127.0.0.1:4747, a scripted engine
```
