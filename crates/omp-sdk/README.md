# omp-sdk

omp ([oh-my-pi](https://omp.sh), npm `@oh-my-pi/pi-coding-agent`) behind `purr_engine::Engine`, through omp's own TypeScript
SDK. omp cannot be linked into Rust, so one long-lived process, the **host**, loads the SDK once and runs every session;
this crate is its typed client. There is no process per turn.

```rust
use std::sync::Arc;
use futures::StreamExt;
use purr_engine::{AllowAll, CancellationToken, Engine, Event, Turn};

#[tokio::main]
async fn main() {
    let omp = omp_sdk::Omp::new("/home/ann/.config/purrbot/omp", || std::fs::read_to_string("/run/secrets/glm_key").ok());
    println!("{}", omp.status().await.text); // omp 19.9.0, or what is missing and the command that puts it there
    let turn = Turn { cwd: "/home/ann/project".into(), prompt: "What is in this folder?".into(), ..Default::default() };
    let mut events = omp.run(turn, Arc::new(AllowAll), CancellationToken::new());
    while let Some(e) = events.next().await {
        if let Event::Text(t) = e {
            print!("{t}");
        }
    }
    omp.close().await;
}
```

With real questions, in a terminal:

```bash
GLM_KEY_FILE=~/.config/purrclaws/glm.key cargo run -p omp-sdk --example chat -- ~/project "Write hello.txt" "What is in it?"
```

It needs `bun` and `bun add -g @oh-my-pi/pi-coding-agent@19.9.0`. The host's own source (`host/`, three files) is compiled
into the program and written to the data folder when a host starts; nothing is installed at run time.

## The parts

| file | what |
|---|---|
| `src/lib.rs` | `Omp`: the engine, its settings, models (kept 10 minutes) and status |
| `src/turn.rs` | one turn: the host's news as events, in the order the contract promises, whatever the host does |
| `src/host.rs` | the process: start, restart (4 times a minute at most), watchdog, backlog limits, its end |
| `src/wire.rs` | the lines between the two, as types |
| `src/store.rs` | omp's session files, read without a host: list and history |
| `host/host.ts` | the host: opens a session from omp's file, runs the turn, closes it |
| `host/gate.ts` | what asks a person, what is refused, the fence's paths |
| `host/tools.ts` | our own `bash`, and the file tools of a fenced turn |
| `host/screen.ts` | not the host's: the extension that tells omp's own screen where to ask for the model |

## How long it takes

Turns that say "ok", `zai/glm-5.4:low`, four runs of six turns on one machine. "First word" is mostly the
wait for the model and varies with it: a second turn was slower than a first one in one of the four. The last column is
the whole turn without the time spent on model calls, so it is the part this crate and omp are responsible for.

| turn | first word | without the model |
|---|---|---|
| first (starts the host and loads omp) | 2.6, 2.8, 3.1 and 5.4 s | 1.13 to 1.40 s |
| second | 1.2, 1.5, 2.6 and 3.1 s | 24 to 36 ms |
| third to sixth | 1.1 to 5.5 s | 11 to 19 ms |

The host takes about 310 MB of memory and stays up. `Omp::load()` loads it before the first turn; the server
does not call it, so nobody pays for a host before somebody uses omp.

## Rules it keeps

- **It asks.** omp runs in its mode `always-ask`, and its permission event goes to the `Approver`. A second check
  (`tool_call_final`, the last thing before a tool runs, with the input that really runs) asks for what omp itself calls
  harmless: web pages and web search. A yes counts for one call with that very input. "Always" is remembered by the server;
  omp only ever hears "once". A tool that does more than its name says asks under another name: a web page is
  `read (fetch)`, so "always" for web pages does not open `ssh://` addresses. No answer, a lost channel and a stop are a no; the reason of a no reaches the model. If the
  gate did not load, the turn fails before the model is called.
- **No key in the host** when the program that uses this crate offers a door (`Omp::through`, as the purrclaws server does): omp
  then asks that program for the model, with a pass that ends with the host, or with the turn when the turn brought a key of
  its own. The same address goes to omp's own screen in a terminal, through a small extension (`host/screen.ts`): omp has no
  variable for it.
- **The key**, without a door, goes over the host's stdin and lives in omp's in-memory auth. It is in no variable, argument, file or log.
  On Linux the host closes `/proc/<its pid>` to other processes of the same user. A key that a command prints is cut out
  before the model, the session file or the page gets it. The file tools do not open `/run/secrets`. *Not covered:* `bash`. If a command
  of the agent can read the key's file, an approved command can use it. That is for the deployment to separate.
- **omp's things.** Settings, caches and the model list are in the data folder (`<data>/omp/agent`), so a person's own
  `~/.omp` neither steers this engine nor is changed by it, with one exception on purpose: sessions (and their pictures)
  are in `~/.omp/agent/sessions` and `blobs`, so `omp --resume <id>` in a terminal and the page work on the same ones.
- **A plan turn** has `read`, `grep`, `glob` and `todo`, nothing else. Reading a web page still asks.
- **A fence**: our own file tools, which work out the real place (symlinks followed) and refuse any other, without a card;
  no shell, no web, no helpers. `@file` in a prompt is not read. omp's own system prompt looks around in the folders above,
  so a fenced turn gets a short one of ours, with the folder's `AGENTS.md` as plain text.
- **A session goes on as it was**: with its own model when none is chosen, and also when its first turn was stopped before
  omp had written a file for it (as long as the server was not restarted in between).
- **One turn cannot take the others down.** A dead host fails the running turns with a reason, its commands are stopped,
  and the next turn starts a new one from omp's files. A host that stands still for 45 s is replaced. A turn that says more
  than 64 MB that nobody reads is stopped. A turn that does not end after Stop keeps its session busy until no other turn
  runs; then the host is replaced. Stop while omp loads does not stop the load. After a `kill -9` of the program that owns it, the host and its command were gone in 57 and 39 ms.

## Left out

No MCP servers, extensions, hooks, tool files, slash commands or rule files of a folder (they would run in the host, next to
the key, without a question), and no `task` (helpers), `eval`, `lsp`, `debug` or `ask` tools. `bash` is ours, not omp's: omp's
runs inside the host process and has one environment for all sessions. Its commands start fresh each time.

The host uses two parts of omp that are not in its public index (`src/modes/runtime-init.ts` and the prepared-extension
option), so a new omp version needs the tests below before it is used.

## Tests

```bash
cargo test -p omp-sdk                     # against a scripted host (tests/fake_host.py, needs python3): no omp, no model
bun test crates/omp-sdk/host              # what asks, the fence, commands: no omp
cargo test -p omp-sdk --test real -- --ignored --test-threads 1 --nocapture     # the real omp and a key: about 45 short turns
```
