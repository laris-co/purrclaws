# thclaws-sdk

[thClaws](https://github.com/thClaws/thClaws) as a library, behind `purr_engine::Engine`. A turn runs inside the program that
uses this crate: no `thclaws` process per turn, so there is nothing to start, and the program itself answers "may it run
this?".

```rust,no_run
use std::sync::Arc;
use futures::StreamExt;
use purr_engine::{Answer, Approver, Ask, CancellationToken, Engine, Event, Turn};
use thclaws_sdk::ThClaws;

struct OnlyWrites;
#[async_trait::async_trait]
impl Approver for OnlyWrites {
    async fn ask(&self, call: Ask) -> Answer {
        if call.tool == "Write" { Answer::Allow } else { Answer::Deny("only writing, today".into()) }
    }
}

fn main() {
    // before anything else: thClaws runs shell commands in a kernel sandbox by starting this program again
    thclaws_sdk::maybe_handle_confine_subcommand();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        // the key is asked for at every turn, and stays in memory
        let thclaws = ThClaws::new(|| std::fs::read_to_string("/run/secrets/glm_key").ok()).key_file("/run/secrets/glm_key");
        let turn = Turn { cwd: "/home/ann/shop".into(), prompt: "Make a sign for the door.".into(), ..Default::default() };
        let mut events = thclaws.run(turn, Arc::new(OnlyWrites), CancellationToken::new());
        while let Some(e) = events.next().await {
            match e {
                Event::Text(t) => print!("{t}"),
                Event::Done(o) => println!("\n{:?}, {} tokens out", o.stop, o.usage.output),
                other => println!("{other:?}"),
            }
        }
    });
}
```

The same as a program, with a question at the terminal before each step ([`examples/turn.rs`](examples/turn.rs)):

```bash
GLM_KEY_FILE=~/glm.key cargo run -p thclaws-sdk --example turn -- ~/shop "Make a sign for the door."
```

## Which tools a turn has

| | tools | the person is asked |
|---|---|---|
| look | Read, Ls, Glob, Grep, PdfRead, DocxRead, XlsxRead, PptxRead, Skill, SkillList, SkillSearch | no |
| write | Write, Edit, TodoWrite | yes |
| act | Bash, WebFetch, WebSearch | yes |
| help | Task: a helper with a history of its own | its Write, Bash … ask like the turn's own |

Plan mode has the first row only. A fence (`Turn::fence`) has the first two: no shell, no network, no helper, and files
only inside the folder, with links followed first. `src/tools.rs` says why each other tool of thClaws is not here.

**PDFs need poppler.** Without `pdftotext` on the machine thClaws would upload a PDF to a service to read it. That never
happens here, whatever the approver says: PdfRead answers that `poppler-utils` is missing. (`ocr: tesseract` is the same
service, so it is refused too.)

**Memory is shared too.** `Grep` stops at 1 MB of found lines, an answer of a tool is kept up to 4 MB (the model gets 50 KB
and a file with the rest), and an office document is measured first: 100 MB unpacked, 5 million cells, and tables as
.xlsx, .xlsm or .xls only.

`Bash`, `Grep`, `TodoWrite` and `Task` have thClaws' names and forms, but are ours: thClaws' own use the folder, the
environment, the usage file or the memory of the whole process. Bash runs in thClaws' kernel sandbox: a command writes only in the turn's folder, the
temporary folder and the package managers' caches, and cannot read `/proc`. Name the file of your key with
`ThClaws::key_file(…)`: then no command can open that either.

## What it keeps apart

Many turns share one process. thClaws keeps some things once per process; this is what happens with each:

| thClaws keeps per process | here |
|---|---|
| the working folder | a task-local one per turn; code outside a turn refuses (`set_multiuser`) |
| the permission mode | always Ask; the gate around each tool asks (`src/gate.rs`) |
| the plan, goals, open tool groups, team mailboxes, the browser | the tools that write them are not offered; a skill cannot open a group |
| the to-do list of the process' folder in every prompt | replaced by the list of the turn's folder |
| hooks, MCP servers and rules of the process' settings | not started: they are programs a repo could bring along |
| the model's key in `ZAI_API_KEY` | not read and not set: the client is made with the key; it is cut out of errors, tool output and commands' environments |

## Sessions

One file per session, thClaws' own form, in the folder it belongs to: `.thclaws/state/sessions/<id>.jsonl`. In that folder
`thclaws --cli --resume <id>` goes on with the same talk in a terminal (it needs a key of its own there, or an address that
takes something else: `ThClaws::screen_asks`), and the next turn
here has what was said. When a talk fills 80 % of what the model can hold, the oldest messages are no longer sent, as in
thClaws; the file and the history keep them.

## Without a key

`thclaws_sdk::script::Script` is a model that follows the prompt line by line (`call Write {…}`, `say …`, `slow`): the tests
use it, and `--script` in the example.

```bash
cargo test -p thclaws-sdk
```
