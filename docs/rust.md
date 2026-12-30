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

## Who gets in

`http/identity.rs` decides it for every request, in this order: an API token or a sign-in cookie (that person), the pairing
token (admin), this computer (admin), a tailnet login that `tailscale serve` names (its owner is admin, anybody else waits for
approval), a public sign-in route, else the sign-in page or a 401. What a header is worth is decided in `http/pair.rs`:

- **This computer** is a connection from loopback that was asked by a loopback name (`localhost`, `127.0.0.1`), without any
  sign of a proxy. A page on another site that points its own name at 127.0.0.1 (DNS rebinding) is a stranger.
- **What a proxy says** (`Tailscale-User-Login`, `X-Forwarded-For`, `Cf-Connecting-Ip`) counts only on a connection from where
  our proxies are: loopback, and in a container its gateway, because `tailscale serve` of the host comes in there.
  `PURRCLAWS_PROXIES` (a comma list of addresses, or `none`) says it otherwise. Publish the container's port on 127.0.0.1
  only: Docker Desktop shows every visitor as the gateway.
- **A wrong key is a 401**, from this computer too. It never falls through to the next way in.

People, their hashes and passkeys are in `users.json`, sign-in cookies in `user-sessions.json`, both 0600 and both as the Bun
server writes them. `http/users.rs` says at its top what ends what. A `users.json` that cannot be read lets nobody in and is never
written over. A connection that stays open asks `users::still_in` now and then: a block counts there too.

Tests: `tests/people.rs` (who gets in, and the attacks), `tests/passkeys.rs` (answers that the Bun server's library took, one
per kind of key; `bun crates/server/tests/fixtures/passkeys.ts` makes new ones), `tests/signin.rs` (sign-in plugins, tailscaled).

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
