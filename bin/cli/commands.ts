// Every purrbot command in one place: its group, one-line summary, usage, flags, notes and examples. The overview
// (`purrbot help`), each command's help (`purrbot help <cmd>`, `<cmd> --help`, `help --json`) and the argument
// parser (which flags a command takes, and of what kind) all read this list, so they cannot drift apart.
import type { Flag, FlagSpec } from "./args";

export type Group = "Chat & sessions" | "Bots & teams" | "Rooms & tasks" | "Wake & sleep" | "Machines & peers" | "Data" | "Server";
export const GROUPS: Group[] = ["Chat & sessions", "Bots & teams", "Rooms & tasks", "Wake & sleep", "Machines & peers", "Data", "Server"];

export type Command = {
  name: string;
  group: Group;
  summary: string; // one line in the overview
  usage: string[]; // without the leading "purrbot "
  flags?: FlagSpec;
  notes?: string[];
  examples?: string[];
  aliases?: string[]; // other names shown with it in the overview
  aliasOf?: string; // a maw-style verb: what it runs
  hidden?: boolean; // not listed in the overview (help <name> still works)
};

// accepted by every command
export const GLOBAL: FlagSpec = {
  ws: { kind: "value", arg: "<id>", help: "the team workspace (default: purrbot ws use, else local)" },
  json: { kind: "bool", help: "machine-readable JSON on stdout" },
  "no-color": { kind: "bool", help: "plain output (NO_COLOR=1 does the same)" },
  help: { kind: "bool", help: "this help (also -h)" },
  version: { kind: "bool", help: "the CLI's version (also -v)" },
};

const f = (kind: Flag["kind"], help: string, arg?: string, extra: Partial<Flag> = {}): Flag => ({ kind, help, ...(arg ? { arg } : {}), ...extra });
const hide = (x: Flag): Flag => ({ ...x, hidden: true });

// one turn: ask, talk, wake <bot>, chat (and the Discord bridge's turns)
const PICK: FlagSpec = {
  session: f("value", "continue this session", "<id>"),
  resume: f("bool", "continue the folder's newest session (never one a herdr pane holds)"),
  new: f("bool", "a fresh session (talk: always ad hoc, never the open pane)"),
  fresh: hide(f("bool", "= --new")),
};
const RUN: FlagSpec = {
  model: f("value", "the model for this turn", "<model>"),
  engine: f("value", "the engine that answers (purrbot engines lists them). Without it the server picks: the session's, the team member's, the folder's, then Settings'", "<thclaws|omp>"),
  auth: f("value", "which credentials", "<server|folder|provider:<id>>"),
  zai: f("bool", "the Z.ai GLM provider (= --auth provider:zai)"),
  edits: f("bool", "permission: Accept edits"),
  skip: f("bool", "permission: Skip all (nothing asks)"),
  ask: f("bool", "permission: Ask me (every tool asks)"),
};
const LOOK: FlagSpec = {
  tools: f("bool", "show each tool call as it runs: its name and a short hint of its input (hidden by default)"),
  trace: f("bool", "under the hood as it happens: thinking, each tool with input and result, timing, cost"),
  debug: f("optional", "--trace plus the server's own log of the turn (--debug raw: every line whole)", undefined, { values: ["raw"] }),
};
const TURN: FlagSpec = {
  ...PICK,
  ...RUN,
  where: f("bool", "the reply ends with WHERE machine/folder/worktree/branch/session"),
  "no-where": f("bool", "no WHERE line (on by default for an oracle found through maw)"),
  dry: f("bool", "print the plan (target, herdr check, session, engine, model) and stop: nothing is sent"),
  ...LOOK,
  ndjson: f("bool", "every server event as it streams, one JSON object per line"),
  verbose: f("bool", "with --json: keep the plan lines on stderr"),
  wait: f("bool", "talk: wait until the open agent is idle, then for its answer, and print it"),
  minutes: f("number", "how long --wait waits, and how long ask waits for a busy session (default 10)", "<n>"),
  "no-wait": f("bool", "ask: a session busy with another chat turn is refused at once, not waited for"),
  live: hide(f("bool", "= talk")),
};
const hidden = (spec: FlagSpec): FlagSpec => Object.fromEntries(Object.entries(spec).map(([k, v]) => [k, hide(v)]));

const ID = "5159fa75-1c2d-4e5f-8a9b-0c1d2e3f4a5b"; // an example session id

export const COMMANDS: Command[] = [
  // ── Chat & sessions
  {
    name: "ask",
    group: "Chat & sessions",
    summary: "one turn with a bot, folder or oracle; the reply streams to stdout",
    usage: ['ask <bot|folder|oracle> "<message>" [flags]'],
    flags: TURN,
    notes: [
      "A target is a workspace bot (id or name, with --ws), a folder path (./repo, ~/x, /abs), or an oracle name `maw locate` knows (neo, laris-co/drdo-oracle). A bare name is tried as an oracle first, then as a folder here.",
      "Output: the reply on stdout; the plan, session, timing and transcript file on stderr. --json prints one object when the turn ends (ok, target, how, session, engine, model, reply, where, steps, costUsd); --ndjson prints every server event.",
      "A session open in a herdr pane never gets a second writer: use talk (types into that pane), or ask without --resume.",
      "A session busy with another chat turn (one turn at a time) is waited for, then the message goes: up to --minutes (10). --no-wait refuses at once. Asking your own session from inside its turn ($PURRBOT_SESSION) waits behind that turn: run it in the background and end the turn.",
      "A turn that ran and failed (no model key, a refusal or a limit of the model's API) is no success, whatever it said before: exit 3, and --json has ok false and error, in the engine's words. Exit 1 is a turn that never began (refused, no server), or one that somebody stopped.",
    ],
    examples: ['purrbot ask neo "what changed today?"', 'purrbot ask ./my-repo "summarise the README" --json', 'purrbot ask neo "run the tests" --resume --trace'],
  },
  {
    name: "talk",
    group: "Chat & sessions",
    summary: "type into the agent open in herdr there; none open or busy: an ad-hoc turn",
    usage: ['talk <bot|folder|oracle> "<message>" [--wait] [--minutes 10] [--new] [--dry] [flags]'],
    aliasOf: "ask --live",
    flags: TURN,
    notes: [
      "An agent open in herdr in that folder gets the message typed into its pane (maw hey), with your pane as the reply address. None open: an ad-hoc turn. Busy: ad hoc too, unless --wait, which waits until it is idle, then waits for its answer (read from its transcript) and prints it.",
      "Ad hoc, talk continues its last session in that folder (remembered in ~/.config/purrbot/cli.json). --new starts a fresh one.",
      "It says where the message went: herdr session, pane, session id.",
    ],
    examples: ['purrbot talk neo "what are you on?" --wait', 'purrbot talk mycelium "pull main and run the tests" --dry', 'purrbot talk ./my-repo "hello" --new'],
  },
  {
    name: "chat",
    group: "Chat & sessions",
    summary: "a terminal chat on the talk session; replies stream",
    usage: ["chat <bot|folder|oracle> [--new] [--engine thclaws|omp] [--model <m>]"],
    flags: { ...PICK, ...RUN, ...LOOK, live: hide(f("bool", "= chat")) },
    notes: [
      "In the chat: /new  /where  /hey <text>  /session  /json  /trace  /debug  /quit. Ctrl-C stops a reply, clears a half-typed line, or leaves on an empty one. A line ending in \\ goes on to the next.",
      "Piped input works: every line gets its answer, then the chat ends.",
    ],
    examples: ["purrbot chat neo", "purrbot chat ./my-repo --new --model zai/glm-5.4", "printf 'hello\\n/quit\\n' | purrbot chat neo"],
  },
  {
    name: "sessions",
    group: "Chat & sessions",
    summary: "recent sessions of every engine, newest first (with --ws: that team's)",
    usage: ["sessions [--ws <id>] [--limit 20]"],
    flags: { limit: f("number", "how many (default 20)", "<n>") },
    examples: ["purrbot sessions --limit 5", "purrbot sessions --ws demo-team --json"],
  },
  {
    name: "locate",
    group: "Chat & sessions",
    summary: "where ask would go for a name: folder, oracle, how it was found (nothing is sent)",
    usage: ["locate <bot|folder|oracle>", "locate --prefer <org,...|none> [<name>]"],
    flags: { prefer: f("value", "save the orgs that win when a name matches oracles in several orgs, in order (none clears)", "<org,...>") },
    notes: [
      "Found the way ask finds it: a workspace bot, a folder, maw-cli's oracle registry (loaded in process), a herdr pane, then the ghq tree. owner/repo must match the folder's git remote and its ghq path, or it is not found. Output: name, owner/repo, folder, how; --json for scripts.",
      "A name that matches oracles in several orgs is listed to pick from, unless orgs were saved with --prefer (in cli.json): then the first of them that has a match is the only org used, and the other orgs' matches are not offered. One match left is the answer; several are listed. maw-cli's own locate does not know the list.",
    ],
    examples: ["purrbot locate people", "purrbot locate laris-co/people-oracle --json", "purrbot locate --prefer laris-co odin"],
  },
  {
    name: "peek",
    group: "Chat & sessions",
    summary: "what a session is doing, from its transcript, in local time (read only)",
    usage: ['peek <session|bot|folder|oracle> [--last 25] [--since "<prompt text>"|HH:MM] [--follow]'],
    flags: {
      last: f("number", "the newest N events (default 25)", "<n>"),
      since: f("value", "from the last prompt holding <text>, or from HH:MM today", "<text|HH:MM>"),
      follow: f("bool", "keep printing new lines (Ctrl-C stops)"),
    },
    notes: [
      "A bot, folder or oracle peeks the session its live herdr pane holds, else its newest. Lines: USER prompts, -> tool calls, <- results, SAY words, FAIL why a turn failed.",
    ],
    examples: ["purrbot peek neo", `purrbot peek ${ID} --since 13:05`, "purrbot peek ./my-repo --follow"],
  },
  {
    name: "agents",
    group: "Chat & sessions",
    summary: "every agent on the server's machine as one table: herdr panes, running turns, flagged",
    usage: ["agents [--minutes 15] [--stalled 10] [--stale 12] [--flagged] [--no-sdk] [--json]"],
    flags: {
      minutes: f("number", "sessions without a pane: written in the last N minutes (default 15)", "<n>"),
      stalled: f("number", "working, but no transcript write for N minutes = STALLED (default 10)", "<n>"),
      stale: f("number", "idle longer than N hours = stale (default 12)", "<n>"),
      flagged: f("bool", "only flagged rows"),
      "no-sdk": f("bool", "skip the titles"),
    },
    notes: [
      "Sources: every running herdr session, whatever agent is in its panes, and the sessions that wrote lately with no pane. online shows the newest line of each; agents is the complete list.",
      "Flags: STALLED = working, transcript not moving · BLOCKED = waiting at a question · GHOST = a restored pane with no program · WAITING = an agent that never got past its start · stale = idle past --stale.",
    ],
    examples: ["purrbot agents", "purrbot agents --flagged", "purrbot agents --json"],
  },
  {
    name: "who",
    group: "Chat & sessions",
    summary: "who is online: one row per agent, its oracle, repo / worktree, pane, status, process (pid), RAM, title",
    usage: ["who [--no-sdk] [--json]"],
    aliases: ["list"],
    flags: { "no-sdk": f("bool", "skip the titles") },
    notes: [
      "Joins the server's spaces view (repo, worktree, branch, pane, pid, RAM of the agent process and of everything under its pane, MCP server count) with the agents view (titles, sessions without a pane). The oracle is the repo name without -oracle.",
    ],
    examples: ["purrbot who", "purrbot list", "purrbot who --json"],
  },
  {
    name: "spaces",
    group: "Chat & sessions",
    summary: "every herdr space like the sidebar: worktree, branch, panes, RAM per pane; closed worktrees; RAM outside herdr",
    usage: ["spaces [--session <herdr session>] [--ram] [--table] [--top 25] [--closed] [--json]"],
    flags: {
      table: f("bool", "one row per pane instead of the sidebar layout"),
      ram: f("bool", "under each pane, what its RAM is made of (the agent, its MCP servers, a dev server ...)"),
      top: f("number", "rows in the who-eats-RAM table (default 25)", "<n>"),
      session: f("value", "only this herdr session", "<name>"),
      closed: f("bool", "list every closed worktree (default: a count per repo)"),
    },
    notes: [
      "Per space: main checkout or wt (linked worktree), branch, uncommitted files, and each pane: agent (thclaws, omp, ...) or shell, its status, its RAM (RSS of the pane's whole process tree), its biggest process. Then worktrees on disk that no open space shows, the agents and bun processes outside every pane, and the machine total.",
    ],
    examples: ["purrbot spaces", "purrbot spaces --session nsm", "purrbot spaces --closed"],
  },
  {
    name: "stale",
    group: "Chat & sessions",
    summary: "only the agents that need a look: idle past --hours, stalled, blocked, ghost panes",
    usage: ["stale [--hours 12] [--stalled 10] [--json]"],
    flags: {
      hours: f("number", "idle longer than N hours = stale (default 12)", "<n>"),
      stalled: f("number", "working, but no transcript write for N minutes = STALLED (default 10)", "<n>"),
    },
    notes: ["purrbot agents --flagged, with --hours for --stale. Next step for a stale one: purrbot talk <folder> \"sync, then sleep\" --wait, then purrbot sleep <session>."],
    examples: ["purrbot stale", "purrbot stale --hours 4", "purrbot stale --json"],
  },
  {
    name: "online",
    group: "Chat & sessions",
    summary: "every agent open in herdr (idle too), how it runs, its newest line",
    usage: ["online [--session <herdr session>] [--status working|idle|done] [--minutes 15] [--table]"],
    flags: {
      table: f("bool", "one aligned row per agent (the newest line cut to fit) instead of two lines each"),
      session: f("value", "only this herdr session (laris-co, nexus, nsm…)", "<name>"),
      status: f("value", "only this status: working, idle, done", "<status>"),
      minutes: f("number", "sessions outside herdr: written in the last N minutes (default 15)", "<n>"),
    },
    notes: [
      "Every agent open in a running herdr session, whether it wrote lately or not; then the chat turns that run now and the sessions written in the last --minutes. Each: where (herdr session + pane, chat turn, asleep), status, time since its last write, folder, newest line (USER prompt, -> tool call, <- result, SAY words, FAIL why a turn failed).",
    ],
    examples: ["purrbot online", "purrbot online --session nexus", "purrbot online --status working --json"],
  },
  {
    name: "active",
    group: "Chat & sessions",
    summary: "every session written lately: who writes it, its newest line",
    usage: ["active [--minutes 15] [--all] [--watch] [--cols 3]", "active --tab [--cols 3] [--max 6] [--minutes 15] [--workspace <id>]"],
    flags: {
      minutes: f("number", "written in the last N minutes (default 15)", "<n>"),
      all: f("bool", "also sessions with nothing in them yet"),
      watch: f("bool", "redraw every 5 s (run it in a pane)"),
      cols: f("number", "block cards in N columns, fluid to the pane's size", "<n>"),
      tab: f("bool", "a new herdr tab: one `purrbot peek --follow` pane per session"),
      max: f("number", "--tab: at most N panes (default 6)", "<n>"),
      workspace: f("value", "--tab: the herdr workspace (default: this pane's)", "<id>"),
      "no-focus": f("bool", "--tab: leave the focus where it is"),
      focus: hide(f("bool", "--tab: focus the new tab (the default)")),
    },
    examples: ["purrbot active", "purrbot active --watch --cols 3", "purrbot active --json --minutes 5"],
  },
  {
    name: "stop",
    group: "Chat & sessions",
    summary: "stop a session's running turn, or every running turn of a bot",
    usage: ["stop <session-id|bot>"],
    examples: [`purrbot stop ${ID}`, "purrbot stop neo"],
  },
  {
    name: "open",
    group: "Chat & sessions",
    summary: "the page's URL, or a session's",
    usage: ["open [session-id]"],
    examples: ["purrbot open", 'open "$(purrbot open)"     # macOS: in the browser'],
  },

  // ── Bots & teams
  {
    name: "ws",
    group: "Bots & teams",
    summary: "team workspaces: list, make, pick one for the CLI, show",
    usage: ["ws [ls]", "ws new <name>", "ws use <id>", "ws show [id]"],
    notes: ["ws use sets the CLI's default --ws in ~/.config/purrbot/cli.json (the page keeps its own choice); ws use local goes back to This computer."],
    examples: ["purrbot ws", "purrbot ws use demo-team", "purrbot ws show --json"],
  },
  {
    name: "bots",
    group: "Bots & teams",
    summary: "a team's bots: id, name, model, folder",
    usage: ["bots [--ws <id>]"],
    examples: ["purrbot bots --ws demo-team"],
  },
  {
    name: "add",
    group: "Bots & teams",
    summary: "add a folder to a team workspace as a bot",
    usage: ['add <folder> [--ws <id>] [--title "..."]'],
    flags: { title: f("value", "what the bot does, one line", "<text>") },
    examples: ['purrbot add ~/Code/my-repo --ws demo-team --title "Release notes"'],
  },
  {
    name: "send",
    group: "Bots & teams",
    summary: "ask another bot through the hub; its answer comes back to you",
    usage: ['send <bot> "<text>" [--to main|all|<session>] [--no-reply] [--ws <id>]'],
    flags: {
      to: f("value", "main (default), all (main + every worktree session), or one session", "<main|all|session>"),
      "no-reply": f("bool", "a report: the answer is not sent back"),
    },
    notes: ["The answer comes back to whoever ran this: inside a purrbot turn ($PURRBOT_TURN) as a new turn in that session; inside a herdr pane ($HERDR_PANE_ID) typed into the pane."],
    examples: ['purrbot send demo-shop "weekly numbers?" --ws demo-team', 'purrbot send demo-shop "status?" --to all --ws demo-team'],
  },
  {
    name: "hey",
    group: "Bots & teams",
    summary: "send and forget: no answer comes back (maw hey)",
    usage: ['hey <bot> "<text>" [--to main|all|<session>] [--ws <id>]'],
    aliasOf: "send --no-reply",
    flags: { to: f("value", "main (default), all, or one session", "<main|all|session>"), "no-reply": hide(f("bool", "always on for hey")) },
    examples: ['purrbot hey demo-shop "the deploy is done" --ws demo-team'],
  },
  {
    name: "reply",
    group: "Bots & teams",
    summary: "a live bot answers a session that asked it",
    usage: ['reply <session> "<text>"'],
    notes: ["Bots are given the exact command; the reply lands in that session as soon as it is free."],
    examples: [`purrbot reply ${ID} "[reply from neo] done, PR #12"`],
  },
  {
    name: "tree",
    group: "Bots & teams",
    summary: "a bot's main + worktree sessions: branch, git, who is writing",
    usage: ["tree <bot> [--ws <id>]"],
    examples: ["purrbot tree demo-shop --ws demo-team"],
  },
  {
    name: "sync",
    group: "Bots & teams",
    summary: "ask every worktree session for a report, hand them to main",
    usage: ['sync <bot> [--ask "..."] [--minutes 6] [--no-wait] [--ws <id>]'],
    flags: {
      ask: f("value", "the question (default: a status report)", "<text>"),
      minutes: f("number", "how long to collect reports (default 6)", "<n>"),
      "no-wait": f("bool", "start it and return"),
    },
    examples: ["purrbot sync demo-shop --ws demo-team", 'purrbot sync demo-shop --ask "what blocks you?" --no-wait --ws demo-team'],
  },
  {
    name: "report",
    group: "Bots & teams",
    summary: "a live worktree agent answers a sync (it is told the command)",
    usage: ['report <sync-id> <session> "<text>"'],
    examples: ['purrbot report k3x9a1 5159fa75 "tests pass, PR open, waiting on review"'],
  },
  {
    name: "move",
    group: "Bots & teams",
    summary: "bring herdr sessions into the chat: close their panes, file them under team bots",
    usage: ["move <session-id...> [--ws <id>]", "move --bot <folder-or-oracle> [--ws <id>]"],
    flags: { bot: f("value", "every idle pane whose folder holds this", "<folder-or-oracle>") },
    notes: ["A pane that is working is never closed. The session id stays the same: it continues in purrbot."],
    examples: ["purrbot move --bot neo-oracle --ws demo-team"],
  },
  {
    name: "file",
    group: "Bots & teams",
    summary: "file a session under its team bot (by the oracle in its path)",
    usage: ["file <session-id> [--ws <id>]"],
    examples: [`purrbot file ${ID} --ws demo-team`],
  },
  {
    name: "brain",
    group: "Bots & teams",
    summary: "a bot's memory index: its status, or build it",
    usage: ["brain <bot|folder> [--ws <id>]", "brain build <bot|folder> [--ws <id>]"],
    notes: ["build streams the build log (--json: one JSON object per line)."],
    examples: ["purrbot brain neo", "purrbot brain build neo"],
  },
  {
    name: "recall",
    group: "Bots & teams",
    summary: "search a bot's memory (its brain)",
    usage: ['recall <bot|folder> "<question>" [--ws <id>]'],
    examples: ['purrbot recall neo "how do we deploy?"'],
  },

  // ── Rooms & tasks
  {
    name: "rooms",
    group: "Rooms & tasks",
    summary: "a team's group and one-to-one rooms",
    usage: ["rooms [--ws <id>]"],
    examples: ["purrbot rooms --ws demo-team"],
  },
  {
    name: "room",
    group: "Rooms & tasks",
    summary: "make a room, or say something in one (its bots answer)",
    usage: ['room new <bot>[,<bot>...] [--name "..."]', 'room <room-id> "<text>" [--from <bot>]'],
    flags: {
      name: f("value", "new: the room's name", "<text>"),
      from: f("value", "post as this bot (a bot posts --from itself)", "<bot>"),
    },
    notes: ["@mentioned bots answer, else every member in turn; a bot's @mention hands the word on."],
    examples: ['purrbot room new demo-shop,demo-ledger --name "Weekly numbers" --ws demo-team', 'purrbot room demo-weekly "totals for week 49?"'],
  },
  {
    name: "tasks",
    group: "Rooms & tasks",
    summary: "the task board: status, bot, title, result",
    usage: ["tasks [--ws <id>]"],
    examples: ["purrbot tasks --ws demo-team"],
  },
  {
    name: "task",
    group: "Rooms & tasks",
    summary: "give a bot a task: it runs now (one turn, fresh session) unless --later",
    usage: ['task <bot> "<title>" [--detail "..."] [--later] [--by <name>] [--ws <id>]'],
    flags: {
      detail: f("value", "more about the task", "<text>"),
      later: f("bool", "put it on the board without running it"),
      by: f("value", "who asks (default: $PURRBOT_BOT_NAME, else you)", "<name>"),
    },
    examples: ['purrbot task demo-shop "count stock for week 49" --ws demo-team', 'purrbot task demo-ledger "check the totals" --later --ws demo-team'],
  },

  // ── Wake & sleep
  {
    name: "wake",
    group: "Wake & sleep",
    summary: "long run: a session stays awake in herdr, woken again after restarts",
    usage: ["wake <session-id> [--quiet <min>] [--hsession <herdr session>]", 'wake <bot> [--prompt "..."]'],
    flags: { quiet: f("number", "fall asleep after that many quiet minutes", "<min>"), hsession: f("value", "the herdr session to wake it in (default: where its repo already runs, else the first)", "<name>"), prompt: f("value", "wake <bot>: what to say (default: read who you are, say you are up)", "<text>"), ...hidden(TURN) },
    notes: ["wake <bot> is maw's verb: one turn on that bot (= ask <bot> <prompt>), with ask's flags."],
    examples: [`purrbot wake ${ID} --quiet 30`, "purrbot wake neo"],
  },
  {
    name: "sleep",
    group: "Wake & sleep",
    summary: "ad hoc again: its herdr pane closes, each message wakes it for one turn",
    usage: ["sleep <session-id> [--short]"],
    flags: { short: f("bool", "stay warm 5 min after each answer") },
    examples: [`purrbot sleep ${ID} --short`],
  },
  {
    name: "keep",
    group: "Wake & sleep",
    summary: "every session's Sleep choice, or set one",
    usage: ["keep", "keep <session-id> <adhoc|short|longrun|default> [--quiet <min>]"],
    flags: { quiet: f("number", "longrun: fall asleep after that many quiet minutes", "<min>") },
    examples: ["purrbot keep", `purrbot keep ${ID} longrun --quiet 60`],
  },
  {
    name: "summon",
    group: "Wake & sleep",
    summary: "the same session into a herdr pane that stays, on its engine's own screen",
    usage: ["summon <session-id> [--hsession <herdr session>] [--show]"],
    flags: { hsession: f("value", "the herdr session to open it in", "<name>"), show: f("bool", "bring the pane to the front") },
    examples: [`purrbot summon ${ID} --show`],
  },
  {
    name: "release",
    group: "Wake & sleep",
    summary: "close the herdr pane holding a session (refused while it works)",
    usage: ["release <session-id>"],
    examples: [`purrbot release ${ID}`],
  },
  {
    name: "skeletons",
    group: "Wake & sleep",
    summary: "herdr spaces left with no agent (after sleep): what runs in them; --close closes them",
    usage: ["skeletons [<space>...] [--close] [--session <herdr session> | --all]"],
    flags: {
      close: f("bool", "close them: what runs in their panes stops (shells, dev servers, tunnels); folders and worktrees stay"),
      session: f("value", "only this herdr session (default: the one this pane is in, else every running one)", "<name>"),
      all: f("bool", "every running herdr session"),
    },
    notes: [
      "A skeleton is a herdr space where no pane runs an agent: sleep closed the agent's pane, and a shell, a dev server or a tunnel is still open in it. Each is listed with what its panes run and the ports they listen on.",
      "Name spaces (the sidebar label, a unique start of it, or the workspace id) to close only those. Refused: a space with an agent in it, the space this command runs in, and one that runs the purrbot server.",
      "herdr is asked again right before closing: a space an agent opened in since the list stays. A worktree's space closes before its repo's main space; a main space whose worktree spaces stay open is skipped.",
    ],
    examples: ["purrbot skeletons", "purrbot skeletons --close", "purrbot skeletons sandbox tui-demo --close", "purrbot skeletons --all --json"],
  },

  // ── Machines & peers
  {
    name: "herdr",
    group: "Machines & peers",
    summary: "the live agents in every herdr session",
    usage: ["herdr"],
    examples: ["purrbot herdr", "purrbot herdr --json"],
  },
  {
    name: "discord",
    group: "Machines & peers",
    summary: "a bot's Discord account: each message is a turn of that bot (runs until Ctrl-C)",
    usage: ["discord <bot|folder|oracle> [--token-pass discord/<repo>-token] [--state <dir>] [--dry] [--allow-all]"],
    flags: {
      "token-pass": f("value", "the bot key's pass entry (default discord/<repo>-token; DISCORD_BOT_TOKEN wins)", "<path>"),
      state: f("value", "the channel state folder with access.json (default ~/.config/purrbot/discord/<folder name>)", "<dir>"),
      dry: f("bool", "show the access rules and stop: the key is not read, nothing connects"),
      "allow-all": f("bool", "Skip all, but only for trusted humans (access.json top-level allowFrom)"),
      skip: f("bool", "= --allow-all"),
      adhoc: f("bool", "always a one-time wake, never the open pane"),
      stateless: f("bool", "a new session for every message, no pane"),
      "no-wait": f("bool", "a busy pane: wake ad hoc instead of waiting for it"),
      minutes: f("number", "how long to wait for a busy pane or an answer (default 10)", "<n>"),
      engine: RUN.engine,
      model: RUN.model,
      auth: RUN.auth,
      zai: RUN.zai,
      edits: hide(RUN.edits),
      ask: hide(RUN.ask),
      live: hide(f("bool", "always on")),
      wait: hide(f("bool", "always on, unless --no-wait")),
    },
    notes: [
      "The gateway runs here. Each allowed message is one turn in the bot's folder, one continuing session per chat (thread, channel or DM). A bot open and idle in herdr gets it typed into its pane instead.",
      "Who may talk: access.json there (dmPolicy, allowFrom, groups, guilds, requireMention), merged with access.local.json (this machine only). The key comes from pass and is never printed. Run it in a herdr pane.",
      "In Discord: !new (a fresh session), !where, !here [30m|2h] and !lock (answer without a tag), !stay and !sleep (trusted: the chat's session into a herdr pane and back).",
    ],
    examples: ["purrbot discord neo --dry", "purrbot discord neo --allow-all"],
  },
  {
    name: "pair",
    group: "Machines & peers",
    summary: "the phone link and its QR code (tailnet HTTPS through tailscale serve)",
    usage: ["pair [--new]"],
    flags: { new: f("bool", "a new pairing token: every paired device must pair again") },
    notes: ["Keep the link private: it is the key to purrbot."],
    examples: ["purrbot pair"],
  },

  {
    name: "users",
    group: "Machines & peers",
    summary: "people and roles: who may use this purrbot (admin = everything, user = their own chats with the team's bots)",
    usage: [
      "users [list]",
      "users invite <name> [--role user|admin] [--display <name>]",
      "users approve <login> [--role user|admin]",
      "users role <login> <user|admin>",
      "users block <login> | users unblock <login> | users remove <login>",
      "users reset <login>",
      "users permission [default|acceptEdits]",
      "users token [name]",
    ],
    flags: { role: f("value", "the role to give", "user|admin"), display: f("value", "the name shown in purrbot", "name") },
    notes: [
      "Admins only (this computer is admin). invite and reset print a one-time link (7 days) that sets the password.",
      "A tailnet login that is not the machine's owner waits for approval: purrbot users lists it as pending.",
      "permission: the mode every user's turn runs in: default (ask) or acceptEdits. Users never skip asks; commands, edits outside the bot's folder and fetches are an admin's to allow.",
      "token: a personal API token for the CLI, SDK and MCP (PURRBOT_TOKEN=...); shown once.",
    ],
    examples: ["purrbot users", "purrbot users invite mai", "purrbot users approve friend@example.com --role user", "purrbot users permission default"],
  },
  {
    name: "signin",
    group: "Machines & peers",
    summary: "how people get in: the sign-in mode, who a sign-in plugin (Google) makes admin, the addresses to register",
    usage: ["signin", "signin mode <owner|nopassword|everything>", "signin admins add <email>...", "signin admins remove <email>..."],
    notes: [
      "owner: only this computer, a paired device and the tailnet owner, as before roles. nopassword: + Google (a sign-in plugin), passkeys, tailnet logins and API tokens. everything (the default): + name and password, invite links.",
      "This computer, a paired device and the tailnet owner get in in every mode, so `purrbot signin mode everything` here always opens it again. A switch that would close the way you came in is refused.",
      "admins: e-mails that come in as admins the first time they sign in with Google (or while they wait); anyone else waits for approval (purrbot users). After that, purrbot users decides.",
      "PURRBOT_SIGNIN=<mode> where purrbot starts wins over this, and then the mode cannot be changed here.",
      "Google sign-in is the signin-google plugin: purrbot plugins set signin-google clientId=<id> clientSecret=<pass entry>, then purrbot plugins on signin-google. Register the addresses `purrbot signin` prints as its redirect URIs.",
      "Tailnet logins are the signin-tailnet plugin, on until turned off: `purrbot plugins off signin-tailnet` sends a tailnet visitor to the sign-in page. The tailnet owner gets in either way.",
    ],
    examples: ["purrbot signin", "purrbot signin mode nopassword", "purrbot signin admins add nat@example.com"],
  },

  // ── Data
  {
    name: "data",
    group: "Data",
    summary: "what purrbot keeps (where, how many files, how big), or export it",
    usage: ["data", "data export [file|-]"],
    notes: ["export writes workspaces, bots, rooms and tasks (not the transcripts) as one JSON file, by default ./purrbot-data-<date>.json. \"-\" writes to stdout: that is how it leaves a container (docker compose exec -T purrclaws purrclaws data export - > backup.json)."],
    examples: ["purrbot data", "purrbot data export ~/purrbot-backup.json"],
  },

  {
    name: "timings",
    group: "Data",
    summary: "how long each message waited, woke and worked, and what it cost; p50 / p90 per oracle",
    usage: ["timings [--oracle <name>] [--since <1d|6h|30m|date>] [--limit <n>] [--json]"],
    flags: {
      oracle: f("value", "only folders whose name holds this", "<name>"),
      since: f("value", "only turns that ended since: 30m, 6h, 1d, 2w, or a date (default 1d)", "<when>"),
      limit: f("value", "newest turns to list (default 30; the p50 / p90 use every turn since)", "<n>"),
    },
    notes: [
      "Every turn leaves an end row in the proof log (#146): wait = start - queued (the caller's queue, e.g. Oracle Chat), wake = first output - start, work = end - first output. A trace id joins the hops of one message.",
      "Only turns since the timings came in are listed; older rows have no end.",
    ],
    examples: ["purrbot timings", "purrbot timings --oracle lisa --since 1w", "purrbot timings --json"],
  },

  // ── Server
  {
    name: "engines",
    group: "Server",
    summary: "the engines a turn can run on: thClaws, omp, and engine plugins",
    usage: ["engines"],
    notes: [
      "Both run on GLM (Z.ai). Settings > Engine has the default; a folder, a team member and one turn (--engine <id>) can say another.",
      "An engine plugin (plugin.json provides engine) brings an ACP agent. Turn it on with purrbot plugins on <id>. thClaws and omp have their switch in Settings > Engines. A folder set to an engine that is off gets a clear refusal, never a quiet answer of another one.",
    ],
    examples: ["purrbot engines", "purrbot ask . --engine omp \"hi\""],
  },
  {
    name: "plugins",
    group: "Server",
    summary: "the plugin library (MQTT, a Cloudflare tunnel...): list, turn on or off, settings, buttons",
    usage: ["plugins [ls]", "plugins on <id>", "plugins off <id>", "plugins set <id> <key>=<value>...", "plugins run <id> <action>"],
    notes: [
      "A plugin is a folder with a plugin.json: the ones that come along, or your own. The server runs each one that is on as its own process; Settings → Plugins shows the same switches.",
      "on waits up to 15 s for the plugin to come up and prints how it went (exit 1 when it fails).",
      "set changes only the keys given; key= clears one. A pass field takes the NAME of a pass entry, never the secret.",
    ],
    examples: [
      "purrbot plugins",
      "purrbot plugins on cloudflare-tunnel",
      "purrbot plugins set mqtt url=mqtt://127.0.0.1:1883 prefix=fleet/m5",
      "purrbot plugins run mqtt test",
      "purrbot plugins off cloudflare-tunnel",
    ],
  },
  {
    name: "status",
    group: "Server",
    summary: "the server: address, machine, version, engine, charter, workspace, herdr",
    usage: ["status"],
    aliases: ["serve"],
    examples: ["purrbot status", "purrbot status --json"],
  },
  {
    name: "serve",
    group: "Server",
    summary: "maw's verb: the server runs by itself (docker compose up), so this shows its status",
    usage: ["serve"],
    aliasOf: "status",
    hidden: true,
  },
  {
    name: "doctor",
    group: "Server",
    summary: "can a message be answered here? server, thClaws, omp, the model key, the charter, herdr (read only)",
    usage: ["doctor"],
    notes: ["Every check only reads. It exits 1 when a check fails (warnings do not)."],
    examples: ["purrbot doctor", "PURRBOT_URL=http://127.0.0.1:4799 purrbot doctor --json"],
  },
  {
    name: "help",
    group: "Server",
    summary: "this overview, or one command's usage, flags and examples",
    usage: ["help [command]", "<command> --help"],
    examples: ["purrbot help talk", "purrbot help --json"],
  },
  {
    name: "version",
    group: "Server",
    summary: "the CLI's version",
    usage: ["version", "--version"],
  },
];

// an alias finds its command too (purrbot list = who); a command's own name wins over another's alias (serve)
const BY_NAME = new Map([...COMMANDS.flatMap((c) => (c.aliases ?? []).map((a) => [a, c] as const)), ...COMMANDS.map((c) => [c.name, c] as const)]);
export const findCommand = (name: string | undefined): Command | undefined => (name ? BY_NAME.get(name) : undefined);
export const commandNames = () => COMMANDS.map((c) => c.name);
// the flags one command takes (null: no such command)
export const specFor = (name: string): FlagSpec | null => {
  const c = BY_NAME.get(name);
  return c ? (c.flags ?? {}) : null;
};
// a flag that takes a value in at least one command (a flag written before its command skips its value)
const VALUE_FLAGS = new Set(COMMANDS.flatMap((c) => Object.entries(c.flags ?? {}).filter(([, v]) => v.kind === "value" || v.kind === "number").map(([k]) => k)));
export const anyValueFlag = (name: string) => VALUE_FLAGS.has(name);
