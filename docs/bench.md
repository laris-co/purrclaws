# Is it fast, and does it stay well

The Rust server and the Bun one, one after the other, on the same made-up home, on the same machine.

```bash
cargo build --release -p purrclaws && bun install && bun --bun vite build
sudo env "PATH=$PATH" bun scripts/bench target/release/purrclaws      # both servers, about 12 minutes
```

Linux only (it reads `/proc`), and as root: the Rust server shuts its `/proc` to everybody else, and the bench stops and says
so rather than count nothing. In a container it needs `--cap-add SYS_PTRACE`. `--quick` is a small run that shows whether the
bench works; `--only rust --part routes,turns --out /tmp/x.json` is a part of it. A full run writes `docs/bench.json` and the
tables below.

The home: 2,000 sessions of 40 messages, one talk of 300 MB, 5 teams of 4, 20 rooms of 60 messages, 40 tasks. The server is
pinned to 4 cores, the asking programs to 4 others. No model is called.

## Not like for like

- **Turns.** The Rust server runs its scripted engine inside itself. The Bun server starts a program for every turn, here a
  shell script of a few lines standing in for thClaws. A real thClaws would cost the Bun server more, a real model would make
  both wait for seconds: the turn numbers say what each server adds, not how fast an answer comes.
- **The talk of 300 MB.** The Rust server reads its newest 16 MB and leaves out what is older; the Bun server reads all of it
  and sends 289 MB to the page. With five people asking at once it took up to 2,972 MB of the 3 GB, and in one of two runs it
  was killed.
- **The memory limit** is 3 GB for the server and the asking programs together.

## What was found and fixed

Numbers of the Rust server before and after, on the machine above. "Before" is main as of 30 December, 21:37.

| what | before | after | cause |
|---|---|---|---|
| every page, and every turn, median | 41 ms | under 5 ms | the second small piece of an answer waited for the client's confirmation (Nagle); main got the same fix on its own meanwhile |
| sessions table (1000 rows), 200 at once, p95 | 417 ms | 171 ms | a tree of 10,000 JSON values was built before it was written |
| a team's rooms, 200 at once, p95 | 109 ms | 20 ms | every room file was read and parsed for every request |
| memory after the routes at 200 at once | 585 MB | 87 MB | above, the log's secret filter on every line, and glibc's arenas (`MALLOC_ARENA_MAX=8` in the image) |

The arenas alone, same binary, only the variable changed:

| `MALLOC_ARENA_MAX` | unset | 8 | 4 | 2 |
|---|---:|---:|---:|---:|
| MB after the routes | 293 | 117 | 94 | 120 |
| MB after the hour of use | 136 | 81 | 68 | 59 |
| sessions table at 200: answers a second | 2,912 | 2,436 | 1,978 | 1,274 |
| sessions table at 200: p95, ms | 137 | 143 | 211 | 299 |

A server that runs without the image (no container) does not have the variable: it keeps the larger numbers.

Also: more than 128 pages that came back in the same moment found the queue of the port full (it is 1024 now).

## Where Bun is better

Fifty terminals opened in the same moment take the Rust server two to five times as long (113 and 193 ms in two runs, Bun 54
and 40), and a typed line comes back later (p95 2.1 and 7.4 ms, Bun 0.59 and 0.54). A few small routes are a fraction of a
millisecond slower at one request at a time (the teams, the tasks, about this server). The Rust server runs more threads
after a burst (168, Bun 14). Not looked into further.

## Does it grow with turns?

Yes, and where it keeps what it keeps was not found, so a leak is not ruled out (#96). The release build with the scripted
engine, resident memory of the server alone, asked on the build machine (32 threads) one turn after another:

| turns | 0 | 1,000 | 5,000 | 10,000 |
|---|---:|---:|---:|---:|
| a new session each, MB | 26 | 48 | 71 | 105 |
| all in one session, MB | 26 | 41 | 49 | 54 |

The scripted engine holds each session's talk in memory, so a part of this is its own.

A second full run of the benchmark, on the same machine as below, showed the same picture: start 14 ms against 410, 90 MB
against 833 at the end of the pressed hour (149 for Bun ten seconds later), 50 terminals open in 116 ms against 52. Memory
after the routes was 119 MB there, 87 in the tables.

## Not measured

A real model, real thClaws or omp turns under load, a run of hours or days, many people on a slow network, macOS, ARM, and a
machine without spare cores. The hour of use is pressed into about a minute. Each number is from one run (the 30 turns: the middle of five) on a
machine that did other work at the same time (load 4 to 9 of 16 threads): differences of a few tens of percent mean nothing.

## The numbers

<!-- numbers -->
Measured on 2026-12-30: 12th Gen Intel(R) Core(TM) i5-12600K, 16 threads, 31 GB, the server on 4 of them; Bun 1.4.5.


### Start (ms)

|  | Rust | Bun |
|---|---:|---:|
| from start to the first answer, a new home | 22 | 390 |
| the same, a home it has seen | 12 | 800 |
| the first list of sessions | 104 | 502 |
| the first look at the talk of 300 MB (see below) | 67 | 1,891 |

### Memory (MB; with every program the server runs)

|  | Rust | Bun |
|---|---:|---:|
| at rest | 43 | 85 |
| after an hour of use pressed into minutes | 80 | 783 |
| ten seconds later | 80 | 155 |
| programs running then | 2 | 2 |
| processor seconds that hour took | 11 | 19 |
| after the 12 routes at 1, 20 and 200 at once | 87 | 193 |
| threads of the server then | 168 | 14 |

### The 12 busiest routes, at 1, 20 and 200 requests at once

| route (ms: median / p95) | KB | Rust 1 | Bun 1 | Rust 20 | Bun 20 | Rust 200 | Bun 200 |
|---|---:|---:|---:|---:|---:|---:|---:|
| the page itself | 0.50 | 0.06 / 0.18 | 0.04 / 0.08 | 0.35 / 0.70 | 0.44 / 0.88 | 3.9 / 7.2 | 4.9 / 6.6 |
| who works now | 0.00 | 0.04 / 0.11 | 0.05 / 0.09 | 0.28 / 1.0 | 0.49 / 1.2 | 3.3 / 9.0 | 5.1 / 7.3 |
| open questions | 0.00 | 0.04 / 0.12 | 0.04 / 0.07 | 0.21 / 0.37 | 0.38 / 0.77 | 2.2 / 4.3 | 4.5 / 6.7 |
| about this server | 0.40 | 0.08 / 0.15 | 0.04 / 0.08 | 0.48 / 1.0 | 0.40 / 0.82 | 5.8 / 13 | 4.8 / 6.9 |
| who am I | 0.20 | 0.06 / 0.24 | 0.04 / 0.09 | 0.28 / 1.0 | 0.41 / 0.84 | 2.9 / 7.7 | 4.8 / 7.2 |
| settings of the composer | 0.10 | 0.04 / 0.08 | 0.04 / 0.08 | 0.22 / 0.43 | 0.46 / 0.92 | 2.4 / 4.7 | 5.3 / 7.7 |
| sessions, 50 rows | 14 | 0.09 / 0.18 | 0.18 / 0.33 | 0.47 / 0.87 | 3.0 / 5.6 | 5.3 / 10 | 33 / 37 |
| sessions table, 1000 rows | 299 | 1.1 / 2.0 | 0.91 / 2.0 | 7.7 / 16 | 15 / 29 | 93 / 171 | 167 / 226 |
| a chat of 40 messages | 26 | 0.10 / 0.20 | 0.11 / 0.21 | 0.57 / 1.1 | 1.4 / 2.9 | 6.8 / 11 | 17 / 23 |
| the teams | 0.70 | 0.19 / 0.30 | 0.08 / 0.15 | 1.1 / 2.6 | 1.1 / 2.2 | 12 / 22 | 13 / 16 |
| a team's rooms | 1.3 | 0.14 / 0.27 | 0.42 / 0.70 | 0.94 / 3.1 | 7.8 / 14 | 9.4 / 20 | 80 / 87 |
| the tasks | 6.3 | 0.21 / 0.67 | 0.07 / 0.13 | 1.2 / 2.5 | 0.94 / 2.0 | 13 / 28 | 11 / 13 |

Errors: Rust 0, Bun 0.

### 200 pages listening to /api/events

|  | Rust | Bun |
|---|---:|---:|
| all of them connected (ms) | 26 | 22 |
| one hears of a new task, median (ms) | 0.78 | 1.6 |
| one hears of it, p95 (ms) | 1.4 | 12 |
| memory for each listener (KB) | 17 | 41 |

### 30 turns at once, scripted engine (five times; the middle one)

|  | Rust | Bun |
|---|---:|---:|
| all 30 done (ms) | 48 | 288 |
| the slowest of the five (ms) | 237 | 684 |
| first words, median (ms) | 10 | 250 |
| first words, p95 (ms) | 13 | 286 |
| the list of sessions meanwhile, p95 (ms) | 6.8 | 153 |
| memory with all of them running (MB) | 62 | 857 |
| errors | 0 | 0 |

### 1,000 turns, one after another

|  | Rust | Bun |
|---|---:|---:|
| a turn, median (ms) | 3.4 | 5.7 |
| a turn, p95 (ms) | 5.8 | 8.9 |
| memory before (MB) | 46 | 91 |
| memory after (MB) | 59 | 102 |
| the server alone at each tenth (MB) | 34 35 38 39 41 42 42 43 45 45 | 100 102 103 109 106 109 107 107 110 108 |
| errors | 0 | 0 |

### A slow reader: an answer of 64 MB, read at about 1 MB a second for 8 seconds

|  | Rust | Bun |
|---|---:|---:|
| the same answer read at full speed first (ms) | 247 | 6,833 |
| memory before (MB) | 48 | 221 |
| the most while it was read (MB) | 54 | 856 |
| another request meanwhile, median (ms) | 0.67 | 0.77 |
| another request meanwhile, the slowest (ms) | 4.1 | 497 |

### 50 terminals

|  | Rust | Bun |
|---|---:|---:|
| all of them open (ms) | 113 | 54 |
| a typed line comes back, median (ms) | 0.44 | 0.40 |
| a typed line comes back, p95 (ms) | 2.1 | 0.59 |
| memory before (MB) | 43 | 85 |
| with them open (MB) | 61 | 96 |
| errors | 0 | 0 |

### Five people open the talk of 300 MB in the same moment (not the same answer: see below)

|  | Rust | Bun |
|---|---:|---:|
| what each gets (MB) | 15 | 289 |
| until the slowest has it (ms) | 205 | 10,841 |
| memory before (MB) | 43 | 874 |
| the most while they got it (MB) | 86 | 2,972 |
| ten seconds later (MB) | 86 | 74 |
<!-- /numbers -->
