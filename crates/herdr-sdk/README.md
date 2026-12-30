# herdr-sdk

[herdr](https://github.com/herdrdev/herdr), the terminal manager for coding agents, through its socket instead of its
command: typed calls, its events as a `Stream`, and a fake herdr for tests.

```rust,no_run
use futures::StreamExt;
use herdr_sdk::{Home, NewWorkspace, Read};

# async fn f() -> herdr_sdk::Result<()> {
let home = Home::from_env();
for s in home.sessions().await.iter().filter(|s| s.running) {
    let herdr = home.session(&s.name)?;

    // who is there, and what do they do?
    for a in herdr.agents().await? {
        println!("{} {} {} {:?} {:?}", s.name, a.pane_id, a.status, a.cwd, a.session_id());
        println!("{}", herdr.read(&a.pane_id, Read::visible()).await?.text);
    }
}

// a space in a folder, a command in it, and what herdr tells about it
let herdr = home.session("demo")?;
let mut events = herdr.everything().await?;
let new = NewWorkspace { cwd: Some("/srv/api".into()), label: Some("api".into()), command: Some("omp".into()), focus: false };
let made = herdr.create_workspace(new).await?;
println!("{}", made.pane.pane_id);
while let Some(event) = events.next().await {
    let event = event?;
    println!("{} {:?} {:?}", event.kind, event.pane_id, event.status);
}
# Ok(()) }
```

The same as a program: `cargo run -p herdr-sdk --example tour` shows what runs on this computer (it only reads);
`... --example tour -- try demo` starts the session `demo` when it does not run, and makes, reads and closes a space in it;
`... -- ask demo w1:p1 "Say hi"` gives the agent in that pane a message and shows its events until it is done.

## What there is

| | |
|---|---|
| sessions | `Home::sessions`, `session(name)`, `ensure(name, program, env)` |
| what is there | `hello`, `agents`, `agent`, `workspaces`, `tabs`, `panes`, `pane`, `running` (the programs in a pane), `snapshot` (all of it, with every pane's size) |
| reading | `read(pane, Read::visible() / recent(n) / unwrapped(n))`, `.in_colour()` |
| typing | `send_text`, `send_keys`, `run` (a line and Enter), `prompt`, `prompt_and_wait` |
| changing | `create_workspace`, `create_tab`, `split`, `close_*`, `focus_*`, `rename_*`, `stop` |
| events | `events(what)`, `everything()` |
| the rest | `call(method, params)`; `herdr api schema --json` lists every method |

## Good to know

- **Where the sockets are.** The unnamed session (`default`): `~/.config/herdr/herdr.sock`. A named one:
  `~/.config/herdr/sessions/<name>/herdr.sock`. `XDG_CONFIG_HOME` moves both. `HERDR_SOCKET_PATH` is set in every pane of
  herdr and names that pane's own session, so it never changes what `default` means here; only a socket outside herdr's
  folder (one mounted into a container) is taken as the unnamed session's.
- **One request, one connection.** herdr closes the connection after its answer. Only a subscription stays open. So a
  `Herdr` holds nothing open, and finds a herdr that restarted by itself. A call takes about 0.15 ms.
- **Versions.** Written against protocol 22 (herdr 0.9.5). Another one is not refused: unknown fields are ignored, missing
  ones and `null` get their default. A call that cannot work there fails with `Error::Protocol`, which names both versions.
- **A prompt can be refused.** `Error::Blocked`: the agent waits at a question of its own. `Error::NotFound`: herdr knows no
  agent in that pane. That can be an agent herdr does not recognize (thClaws): `run` types into any pane.
- **A state that changed** comes as `pane.agent_status_changed`, only for the panes that were named (`Watch::Status`).
  `everything()` names the ones there are. Closing a space tells `workspace.closed`, not `pane.closed` for each pane in it.
- **A folder that is not there**: herdr opens the home folder without a word. Look before `create_workspace`.
- **`Home::ensure` starts the herdr program**: a server that does not run cannot be asked to start. It is the only place.

## Tests

`herdr_sdk::fake::FakeHerdr` listens at a real socket in a folder of the test and answers from a recording of herdr 0.9.5,
or with what the test says. On macOS keep that folder's path short (`TMPDIR=/tmp`): a socket's path has at most 103 bytes.
