# The Rust server beside the recorded answers

Written by `bun scripts/contract check --parity docs/contract/parity.md ./target/debug/purrclaws`: do not edit it.

Of 1436 questions, 1246 are answered as the Bun server answered them, 190 differ as wanted, 0 differ, 0 are missing.
[README.md](README.md) says how the answers were recorded and how they are compared.

| group | routes | cases | ok | allowed | differs | missing |
|---|--:|--:|--:|--:|--:|--:|
| `shell` | 11 | 39 | 30 | 9 | 0 | 0 |
| `roles` | 156 | 486 | 483 | 3 | 0 | 0 |
| `people` | 16 | 59 | 56 | 3 | 0 | 0 |
| `signin` | 13 | 48 | 31 | 17 | 0 | 0 |
| `settings` | 13 | 38 | 25 | 13 | 0 | 0 |
| `system` | 15 | 28 | 22 | 6 | 0 | 0 |
| `turns` | 13 | 39 | 18 | 21 | 0 | 0 |
| `omp` | 6 | 16 | 0 | 16 | 0 | 0 |
| `sessions` | 20 | 92 | 73 | 19 | 0 | 0 |
| `claude-code` | 9 | 15 | 1 | 14 | 0 | 0 |
| `events` | 1 | 3 | 3 | 0 | 0 | 0 |
| `files` | 3 | 17 | 14 | 3 | 0 | 0 |
| `proof` | 5 | 14 | 14 | 0 | 0 | 0 |
| `teams` | 20 | 99 | 94 | 5 | 0 | 0 |
| `charter` | 7 | 24 | 23 | 1 | 0 | 0 |
| `rooms` | 5 | 22 | 21 | 1 | 0 | 0 |
| `tasks` | 6 | 23 | 20 | 3 | 0 | 0 |
| `herdr` | 10 | 18 | 14 | 4 | 0 | 0 |
| `term` | 1 | 9 | 7 | 2 | 0 | 0 |
| `hub` | 6 | 23 | 19 | 4 | 0 | 0 |
| `plugins` | 5 | 25 | 20 | 5 | 0 | 0 |
| `brain` | 7 | 24 | 21 | 3 | 0 | 0 |
| `mcp` | 1 | 14 | 14 | 0 | 0 | 0 |
| `debug` | 5 | 7 | 6 | 1 | 0 | 0 |
| `data` | 4 | 7 | 6 | 1 | 0 | 0 |
| `edges` | 85 | 221 | 193 | 28 | 0 | 0 |
| `chains` | 5 | 7 | 5 | 2 | 0 | 0 |
| `engine-plugin` | 11 | 19 | 13 | 6 | 0 | 0 |
| **all** | 158 | 1436 | 1246 | 190 | 0 | 0 |

## The differences that are wanted

One line for each row of [`allowed.json`](../../test/contract/allowed.json), which has the whole answers: the case, the place in
the answer, what is right there when it is short, and why. A `*` stands for anything.

### shell

- `shell/origin-null` at `status`, right: `403`: a page with no origin of its own (Origin: null) is another site's page; the old code fell over it with a 500
- `shell/origin-null` at `body`, right: `{"error":"origin not allowed"}`: a page with no origin of its own (Origin: null) is another site's page; the old code fell over it with a 500
- `shell/head#HEAD /api/sessions/*` at `headers.etag`: the messages of every engine's session have a version, so the page is told 304; the old code gave one only to Claude Code's (#22)
- `shell/document` at `body.operations[165]`: the same route in the API document (#111)
- `shell/document` at `body.operations[4]`: taking a model service away, in the API document (#115)
- `shell/document` at `body.operations[44]`: the list of model services, in the API document (#115)
- `shell/document` at `body.operations[167]`: adding a model service, in the API document (#115)
- `shell/document` at `body.operations[43]`: which model answers in a chat, in the API document (#119)
- `shell/document` at `body.operations[166]`: choosing it, in the API document (#119)
- `shell/document` at `body.title`, right: `purrclaws API`: the document has our own title (#20)
- `shell/document` at `body.operations[72]`: the session tail route is in the API document now; the old server never put it there (#92)
- `shell/document` at `body.operations[112]`: the route that stops a brain build is in the API document now; the old server never put it there (#92)
- `shell/sign-in-page` at `body[0]`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `shell/sign-in-page` at `body[5]`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `shell/waiting-page` at `body[0]`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `shell/waiting-page` at `body[5]`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `shell/not-allowed-page` at `body[0]`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `shell/not-allowed-page` at `body[5]`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `shell/invite-page` at `body[0]`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `shell/invite-page` at `body[6]`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `shell/invite-page-too-old` at `body[0]`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `shell/a-page-on-this-computer` at `status`, right: `403`: a page on another localhost port (its Origin is not the Host it asks) is another program; the old code trusted any 127.0.0.1/localhost origin, which let a neighbour drive and read the API (#13)
- `shell/a-page-on-this-computer` at `body`, right: `{"error":"origin not allowed"}`: a page on another localhost port is another program; the old code trusted any 127.0.0.1/localhost origin (#13)
- `shell/sign-in-page` at `body`: the pages before signing in speak Thai to a Thai reader and say when a pairing link is dead: a few script lines more
- `shell/invite-page` at `body`: the pages before signing in speak Thai to a Thai reader and say when a pairing link is dead: a few script lines more
- `shell/sign-in-page` at `body[6]`: the sign-in page's inline script carries a per-request CSP nonce now, so no page can inject one (#13)
- `shell/waiting-page` at `body[5]`: the waiting page's inline script carries a per-request CSP nonce now (#13)
- `shell/invite-page` at `body[7]`: the set-password page's inline script carries a per-request CSP nonce now (#13)

### roles

- `roles/the-table` at `body.routes[route=GET /api/sessions/:id/tail]`: the end of a session with times, for the command line: the old one read Claude Code's transcripts itself (#13)
- `roles/the-table` at `body.routes[route=PUT /api/engines/:id]`: an engine of this server has a switch, as an engine plugin has: a route the old backend did not have (#111)
- `roles/the-table` at `body.routes[route=GET /api/model-services]`: models besides Z.ai's are asked at a model service: routes the old backend did not have (#115)
- `roles/the-table` at `body.routes[route=PUT /api/model-services/:id]`: a model service is added or changed (#115)
- `roles/the-table` at `body.routes[route=DELETE /api/model-services/:id]`: a model service is taken away (#115)
- `roles/the-table` at `body.routes[route=GET /api/model-choice]`: the app asks which model answers in a chat: a route the old backend did not have (#119)
- `roles/the-table` at `body.routes[route=PUT /api/model-choice]`: the app chooses it (#119)
- `roles/the-table` at `body.routes[route=POST /api/brain/build/stop]`: a build can be stopped: a route the old backend did not have (#23)
- `roles/a-user-meets-admin-routes#POST /api/plugins/ghost`: a refusal is a 403 here as on every other admin route; the old answer did not fit the route's schema and became a 500
- `roles/another-sites-page#POST /api/plugins/ghost`: a refusal is a 403 here as on every other admin route; the old answer did not fit the route's schema and became a 500

### people

- `people/passkey-options` at `body.rp.name`, right: `purrclaws`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `people/password-change` at `headers.set-cookie[0]`: the sign-in cookie is __Host- now (Secure, Path=/, no Domain) so a neighbour on another loopback port cannot plant one; the old name was purrbot_user (#13)
- `people/password-changed-old-cookie` at `headers.set-cookie[1]`, right: `__Host-purrbot_user=; HttpOnly; Max-Age=0; Path=/; SameSite=Lax; Secure`: a new password also clears the __Host- cookie (#13)

### signin

- `signin/password-in-and-out` at `["the page says sign in"].body.says`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/no-password#POST /api/auth/login` at `body.error`, right: `name and password: off on this purrclaws (sign-in: no password)`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/owner-only#POST /api/auth/login` at `body.error`, right: `name and password: off on this purrclaws (sign-in: owner only)`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/no-password#POST /api/auth/invite` at `body.error`, right: `invite links: off on this purrclaws (sign-in: no password)`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/owner-only#POST /api/auth/passkey/options` at `body.error`, right: `passkeys: off on this purrclaws (sign-in: owner only)`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/owner-only-google` at `body.says`, right: `sign-in plugins (Google): off on this purrclaws (sign-in: owner only). Back to sign-in`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/owner-only#[mai] GET /api/me` at `body.error`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/owner-only#[noi] GET /api/me` at `body.error`, right: `tailnet logins: off on this purrclaws (sign-in: owner only): only its owner gets in`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/no-password#[local] POST /api/users/invite` at `body.error`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/owner-only-page` at `body.says`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/owner-only-page-tailnet` at `body.says`, right: `This purrclaws is for its owner only, and noi@example.com is not its owner.`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `signin/invite-accept` at `headers.set-cookie[0]`: the sign-in cookie is __Host- now so a neighbour cannot plant one; the old name was purrbot_user (#13)
- `signin/password-in-and-out` at `login.headers.set-cookie[0]`: the sign-in cookie is __Host- now so a neighbour cannot plant one; the old name was purrbot_user (#13)
- `signin/password-in-and-out` at `logout.headers.set-cookie[1]`, right: `__Host-purrbot_user=; HttpOnly; Max-Age=0; Path=/; SameSite=Lax; Secure`: signing out also clears the __Host- cookie (#13)
- `signin/password-in-and-out` at `["and no longer"].headers.set-cookie[1]`, right: `__Host-purrbot_user=; HttpOnly; Max-Age=0; Path=/; SameSite=Lax; Secure`: signing out also clears the __Host- cookie (#13)
- `signin/logout-nobody` at `headers.set-cookie[1]`, right: `__Host-purrbot_user=; HttpOnly; Max-Age=0; Path=/; SameSite=Lax; Secure`: logging out clears the __Host- cookie too (#13)
- `signin/passkey-in` at `["signed in"].headers.set-cookie[0]`: the sign-in cookie is __Host- now so a neighbour cannot plant one; the old name was purrbot_user (#13)
- `signin/google-start` at `["and a cookie for the way back"][0]`: the sign-in flow cookie is __Host- now, which forbids a Path, so Path=/ not Path=/api/auth/signin; the old name was purrbot_signin (#13)
- `signin/google-back-without-a-start` at `headers.set-cookie[0]`, right: `__Host-purrbot_signin=; HttpOnly; Max-Age=0; Path=/; SameSite=Lax; Secure`: the sign-in flow cookie is __Host- now, cleared at Path=/; the old name was purrbot_signin at Path=/api/auth/signin (#13)
- `signin/google-back-stopped` at `headers.set-cookie[0]`, right: `__Host-purrbot_signin=; HttpOnly; Max-Age=0; Path=/; SameSite=Lax; Secure`: the sign-in flow cookie is __Host- now, cleared at Path=/; the old name was purrbot_signin at Path=/api/auth/signin (#13)

### settings

- `*broken-json` at `status`, right: `400`: a body that is not JSON is the asker's mistake (400); some old routes answered 500
- `settings/engines*` at `body[id=thclaws].kind`, right: `builtin`: thClaws is part of the server, not a plugin with a process of its own
- `settings/engines*` at `body[id=thclaws].note`: thClaws is part of the server, not a plugin with a process of its own
- `settings/engines*` at `body[id=thclaws].status`: thClaws is part of the server, not a plugin with a process of its own
- `settings/engines*` at `body[id=thclaws].on`: thClaws is part of the server, not a plugin with a process of its own
- `settings/auth*` at `body.tokens`, right: `[]`: what a turn can run on is what thClaws or omp can use: Claude logins are gone (#20)
- `settings/models-unknown-provider`: a key that Settings does not have is said so, as POST /api/turn says it; the old backend answered an empty list, because it had no Claude Code here to ask (#50)
- `settings/auth*` at `body.providers`, right: `[]`: what a turn can run on is what thClaws or omp can use: only providers on Z.ai are offered, and the test home has none (#20)
- `settings/auth*` at `body.folder.gateway`, right: `api.z.ai`: a turn with a GLM key goes to Z.ai; the old null reads as Claude on the page (#20)
- `settings/auth*` at `body.server.gateway`, right: `api.z.ai`: a turn with a GLM key goes to Z.ai; the old null reads as Claude on the page (#20)
- `settings/auth-folder-*` at `body.folder.token`, right: `null`: a team file that names a Claude login runs on the folder's own key or the server's (#20)
- `settings/auth-folder-*` at `body.folder.hasClaudeAuth`, right: `false`: a team file that names a Claude login runs on the folder's own key or the server's (#20)
- `settings/engines*` at `body[id=omp].note`, right: `oh-my-pi through its SDK: one host for all turns, approval cards`: omp runs in one host of the server's own, not one process per folder (#38)
- `settings/engines*` at `body[id=omp].status`: omp says its version, or the command that installs it
- `settings/engine-models` at `body`: the models thClaws has a key for, from its own catalogue; the old plugin read the one of its command line
- `settings/omp-models` at `body`: the models of the real omp; the recorded stand-in made two up
- `settings/models-unknown-provider`: a provider that is not there is said, instead of an empty list; the section is called Engines now (#40)

### system

- `system/info` at `body.fenced`, right: `false`: new: is this server fenced off from the commands of its agents (docs/security.md); the check runs it on this computer, where it is not
- `system/info` at `body.claude`, right: `thclaws`: there is no Claude Code here: `claude` is the page's old name for what runs a turn, the default engine
- `system/info*` at `body.claudeVersion`: there is no Claude Code here: `claudeVersion` is the page's old name for the default engine's own version
- `system/info` at `body.gateway`, right: `api.z.ai`: a turn with a GLM key goes to Z.ai; the old null reads as Claude on the page (#20)
- `system/where` at `body["<home>/Code/github.com/demo-org/alpha-oracle/web"].worktree`, right: `null`: a subfolder of a repository is no worktree; the old code called it one (#20)
- `system/info-as-user`: a person with role user gets the name and version, no paths, and an empty list of terminals; the old filter sent {open: 0} there, which did not fit the schema, so every such person got a 500
- `system/pair-token-from-away` at `body.error`, right: `only from the computer running purrclaws`: the app says its own name, purrclaws; the command is still called purrbot (#39)
- `system/audit` at `body`: a pairing that worked is in the audit log too; the old code took the token out of the address before it looked for it there (#39)
- `system/audit-all` at `body`: a pairing that worked is in the audit log too; the old code took the token out of the address before it looked for it there (#39)

### turns

- `turns/*-kept` at `headers.etag`: the messages of every engine's session have a version, so the page is told 304; the old code gave one only to Claude Code's (#22)
- `turns/a-turn-that-fails` at `stream[1].message`: the words of a failure are the engine's own; that the turn says some is what counts
- `turns/*` at `*.apiMs`, right: `<ms>`: the engine says how long the model took; the old server did not know
- `turns/*` at `*.costUsd`: what the tokens cost at the list price; thClaws' command line did not say
- `turns/*` at `*.turns`, right: `2`: thClaws counts every call of the model (here two: one that lists the folder, one that answers); its command line counted one per message
- `turns/*` at `*.numTurns`, right: `2`: thClaws counts every call of the model (here two: one that lists the folder, one that answers); its command line counted one per message
- `turns/*` at `*.creds[0]`, right: `glm_key`: the key comes from the server's file, and its name is the file's; the old server handed it over in ZAI_API_KEY
- `turns/*` at `*[3].blocks[0].text`: what the folder holds, as thClaws' own Ls lists it; the recorded stand-in listed nothing
- `turns/*-kept` at `body[*].blocks[0].text`: what the folder holds, as thClaws' own Ls lists it; the recorded stand-in listed nothing
- `turns/leaving-is-no-stop` at `["all of it is kept"].body[*].blocks[0].text`, right: `.thclaws/
todo.md`: what the folder holds, as thClaws' own Ls lists it; the recorded stand-in listed nothing
- `turns/*` at `*body[*].model`: a message that is only a tool call says its model too
- `turns/argument-that-is-no-flag` at `body.error`, right: `unexpected argument "hello" (flags only, e.g. --model zai/glm-5.4)`: the example names a model there is here
- `turns/unknown-token`: a Claude login (token:…) opens nothing for thClaws and omp: the turn runs on the server's GLM key, so settings from the old server do not stop a chat (#20)
- `turns/provider-without-a-key` at `body.error`: a provider that is not Z.ai is refused before its key is looked for: no engine here could use it (#20)
- `turns/new-chat-meta`: a session is there from the first question on; the old server knew an engine's session only once its list was read again
- `turns/new-chat-status` at `body.engine`, right: `thClaws`: thClaws is part of the server, not a plugin with a process of its own
- `turns/a-bots-turn` at `["what the bot remembers of it"].body`: a bot remembers a turn on every engine; the old server only one on Claude Code
- `turns/a-provider-of-the-settings`: a provider that is not Z.ai is refused: no engine here could use it (#20)
- `turns/new-chat-in-its-folder` at `body[sessionId=<chat>].tag`, right: `purrbot:demo-team:alpha-oracle`: a chat in a member's own folder is that member's: it carries its tag, so the team's History lists it (#59)

### omp

- `omp/kept` at `headers.etag`: the messages of every engine's session have a version, so the page is told 304; the old code gave one only to Claude Code's (#22)
- `omp/skip-all` at `it asked`, right: `false`: Skip all named by the turn counts for omp too; the old code asked unless the folder's prefs said it
- `omp/kept` at `*.model`, right: `zai/glm-5.4`: a model has its provider's name in front, as the picker and a new turn write it
- `omp/*` at `*.apiMs`, right: `<ms>`: the engine says how long the model took; the old server did not know
- `omp/*` at `*.costUsd`: what the tokens cost at the list price; the recorded stand-in cost nothing
- `omp/*` at `*.turns`: omp counts every call of the model (two when it uses a tool); the recorded stand-in counted one per message
- `omp/*` at `*[0].model`, right: `zai/glm-5.4`: the model that answers, and not the engine's name
- `omp/*` at `*body[trace=*].model`, right: `zai/glm-5.4`: the model that answers, and not the engine's name
- `omp/*` at `*.creds[0]`, right: `glm_key`: the key comes from the server's file, and its name is the file's; the old server handed it over in ZAI_API_KEY
- `omp/*` at `*].blocks[0].text`: the words of the real omp's own tool; the stand-in had others
- `omp/*` at `*.denied[0]`: the tool the person said no to is named, as for every engine; the old server left it out for omp
- `omp/leaving-is-no-stop` at `*.model`, right: `zai/glm-5.4`: a model has its provider's name in front, as the picker and a new turn write it
- `omp/a-turn-that-fails` at `[1].message`: the words of a failure are the engine's own; that the turn says some is what counts
- `omp/one-writer-and-stop` at `stream[4].tokens.out`, right: `0`: a turn that is stopped has no count of its words: the model says it at the end
- `omp/stopped-while-it-waits` at `stream[6].tokens`: only the call that ended is counted
- `omp/warm` at `body`, right: `[{"key":"<which process>","busy":false,"sessions":[]}]`: one host runs every omp session and holds none between turns; the old server kept a process per folder (#38)
- `omp/skip-all` at `["how it ended"].sessionId`, right: `<uuid skip-all.1>`: Skip all named by the turn counts for omp too; the old code asked unless the folder's prefs said it

### sessions

- `sessions/rename`: the old code could rename only Claude Code's transcripts; a thClaws or omp session takes a name too
- `sessions/rename-omp`: the old code could rename only Claude Code's transcripts; a thClaws or omp session takes a name too
- `sessions/rename-nobody`: 404 for a session that is not there, as the routes beside it answer
- `sessions/rename-shown` at `body.title`, right: `The login page`: the old code could rename only Claude Code's transcripts; a thClaws or omp session takes a name too
- `sessions/list-after` at `body.rows`: shows the new names, and what fork made
- `sessions/file-no-team-has-it`: a session in a bot's own folder is filed under that bot, also when the folder is not called …-oracle (#22)
- `sessions/messages*` at `headers.etag`: the messages of every engine's session have a version, so the page is told 304; the old code gave one only to Claude Code's (#22)
- `sessions/fork`: an engine that can copy a session may fork it; the old code could copy only Claude Code's
- `sessions/fork-omp`: an engine that can copy a session may fork it; the old code could copy only Claude Code's
- `sessions/summon-omp` at `body.error`, right: `no herdr session is running, and the default one did not start`: thClaws and omp sessions run in herdr too, opened by their own engine; the old code knew Claude Code's only (#51). What it says depends on whether omp is installed there
- `sessions/keep-long-run-omp` at `body.error`, right: `no herdr session is running, and the default one did not start`: thClaws and omp sessions run in herdr too, opened by their own engine; the old code knew Claude Code's only (#51). What it says depends on whether omp is installed there
- `sessions/fork-herdr` at `body.error`, right: `no herdr session is running`: thClaws and omp sessions run in herdr too, opened by their own engine; the old code knew Claude Code's only (#51)
- `sessions/messages-omp*` at `*.model`: a model has its provider's name in front, as the picker and a new turn write it
- `sessions/summon` at `body.error`, right: `no herdr session is running, and the default one did not start`: thClaws and omp sessions run in herdr too, opened by their own engine; the old code knew Claude Code's only (#51)
- `sessions/keep-long-run` at `body.error`, right: `no herdr session is running, and the default one did not start`: thClaws and omp sessions run in herdr too, opened by their own engine; the old code knew Claude Code's only (#51)

### claude-code

- `claude-code/list` at `body[sessionId=d4000000-0000-4000-8000-000000000001]`: purrclaws reads no Claude Code transcripts: the same list without the Claude session
- `claude-code/list-after` at `body[sessionId=d4000000-0000-4000-8000-000000000001]`: purrclaws reads no Claude Code transcripts: neither that session nor a copy of it is listed
- `claude-code/list-after` at `body[sessionId=<copy>]`: purrclaws reads no Claude Code transcripts: neither that session nor a copy of it is listed
- `claude-code/table` at `body.rows[sessionId=d4000000-0000-4000-8000-000000000001]`: purrclaws reads no Claude Code transcripts: the table has no row for them
- `claude-code/table` at `body.rows[sessionId=d4000000-0000-4000-8000-000000000002]`: purrclaws reads no Claude Code transcripts: the table has no row for them
- `claude-code/table` at `body.rows[sessionId=<copy>]`: purrclaws reads no Claude Code transcripts: the table has no row for them
- `claude-code/messages`: purrclaws reads no Claude Code transcripts: no messages
- `claude-code/messages-after-the-rename`: purrclaws reads no Claude Code transcripts: no messages
- `claude-code/messages-unchanged`: purrclaws reads no Claude Code transcripts: no messages, so there is no version to hold on to
- `claude-code/rename`: purrclaws reads no Claude Code transcripts: there is no such session to rename
- `claude-code/renamed`: purrclaws reads no Claude Code transcripts: there is no such session
- `claude-code/fork`: purrclaws reads no Claude Code transcripts: there is no such session to fork
- `claude-code/file`: purrclaws reads no Claude Code transcripts: the session is nobody's to file
- `claude-code/health`: purrclaws reads no Claude Code transcripts: health says only what needs no transcript
- `claude-code/health-at-its-limit`: purrclaws reads no Claude Code transcripts: health says only what needs no transcript, so no limit is seen
- `claude-code/fork-meta`: purrclaws reads no Claude Code transcripts: no copy was made, so there is none to ask about
- `claude-code/fork-messages`: purrclaws reads no Claude Code transcripts: no copy was made, so there is none to ask about

### files

- `files/upload-empty` at `status`, right: `400`: an empty upload is the asker's mistake; the old code answered 500
- `files/upload-too-big` at `status`, right: `413`: a file over the limit is a 413; the old code answered 500

### teams

- `teams/room-in` at `body[0].did`, right: `no awake member on this machine`: rooms are made over herdr's socket: the program herdr-room is not needed, so what is missing is somebody awake (#49)
- `teams/icon-no-such-folder` at `status`, right: `400`: no such folder is a 400, as POST /api/turn answers; the old code answered 500
- `teams/icon-not-a-picture` at `status`, right: `400`: a file that is no picture is the asker's mistake; the old code answered 500
- `teams/check#POST /api/workspaces/check {"path":"{home}/Downloads/team.zip"}` at `body.lines`: a long run is not only for Claude Code here: an engine may have a terminal of its own (thClaws and omp have), and one without is still warned of (#27)
- `teams/check-the-teams-file` at `body.lines`: a long run is not only for Claude Code here: an engine may have a terminal of its own (thClaws and omp have), and one without is still warned of (#27)

### charter

- `charter/charter` at `body.check`, right: `[]`: a long run is not only for Claude Code here: an engine may have a terminal of its own (thClaws and omp have), and one without is still warned of (#27)

### rooms

- `rooms/say-and-be-answered` at `["the first answer (the engine says back what it was sent)"].text`: a task's and a room's first words name purrclaws; the page and the app know the old words and the new
- `rooms/say-and-be-answered` at `["the room after both"].body.messages[id=<id say-and-be-answered.3>].text`: a task's and a room's first words name purrclaws; the page and the app know the old words and the new

### tasks

- `tasks/run-where-the-folder-is-gone` at `result`, right: `no such folder: <home>/.purrbot-bots/gamma-oracle`: there is no HTTP call inside the server any more, so no "turn failed: HTTP 400" stands around the reason (#47)
- `tasks/new-and-run` at `["when it is done"].body.result`: a task's and a room's first words name purrclaws; the page and the app know the old words and the new
- `tasks/run` at `["when it is done"].body.result`: a task's and a room's first words name purrclaws; the page and the app know the old words and the new

### herdr

- `herdr/layout`: no herdr on this machine means no panes, as GET /api/herdr says; the old code answered 500 with the runtime's own words. note says why it is empty (#49)
- `herdr/map`: no herdr on this machine means no panes, as GET /api/herdr says; the old code answered 500 with the runtime's own words. note says why it is empty (#49)
- `herdr/targets`: no herdr on this machine means no panes, as GET /api/herdr says; the old code answered 500 with the runtime's own words. note says why it is empty (#49)
- `herdr/spaces` at `body.note`: the page says in words why it is empty (#49)

### term

- `term/refused#GET /api/term?session=a1000000-0000-4000-8000-000000000001`: a thClaws session opens in thClaws' own terminal; well asked, but not by a WebSocket (#57)
- `term/a-session-in-a-terminal` at `["what it says about itself"][0].command`: without the flag omp runs every command unasked in a terminal (#51); the extension sends omp's own screen to this server for the model, as it has no key (#52)

### hub

- `hub/tree` at `body.nodes[1].last`: a thClaws or omp session has last words too (nodes[].last); the old code read them only from Claude Code's transcripts
- `hub/tree` at `body.nodes[2].last`: a thClaws or omp session has last words too (nodes[].last); the old code read them only from Claude Code's transcripts
- `hub/tree` at `body["last words in the report"]`: a thClaws or omp session has last words too (nodes[].last); the old code read them only from Claude Code's transcripts
- `hub/sync` at `["when all are in"].reports[session=a1000000-0000-4000-8000-000000000005].text`, right: `no such folder: <home>/Code/github.com/demo-org/alpha-oracle/wt/old-idea`: there is no HTTP call inside the server any more, so no "turn failed: HTTP 400" stands around the reason (#47)
- `hub/sync` at `["what main was told"][2][1]`, right: `   no such folder: <home>/Code/github.com/demo-org/alpha-oracle/wt/old-idea`: there is no HTTP call inside the server any more, so no "turn failed: HTTP 400" stands around the reason (#47)
- `hub/send-to-a-bot-with-no-session-yet` at `["the session it started"].body[*].blocks[0].text`, right: `.thclaws/
todo.md`: what the folder holds, as thClaws' own Ls lists it; the recorded stand-in listed nothing
- `hub/send-to-a-bot-with-no-session-yet` at `*body[*].model`, right: `zai/glm-5.4`: a message that is only a tool call says its model too
- `hub/tree` at `body.report[16]`: the hub names the person who is signed in, and "the person who runs this" where nobody is known; the old code wrote Nat (#60)
- `hub/tree-no-sessions` at `body.report[4]`: the hub names the person who is signed in, and "the person who runs this" where nobody is known; the old code wrote Nat (#60)
- `hub/send-to-a-bot-with-no-session-yet` at `["the session it started"].body[uuid=<id send-to-a-bot-with-no-session-yet.2>].blocks[0].text`: the hub names the person who is signed in, and "the person who runs this" where nobody is known; the old code wrote Nat (#60)
- `hub/send-to-a-bot-with-no-session-yet` at `["the session it started"].body[uuid=<id send-to-a-bot-with-no-session-yet.5>].blocks[0].text`: the hub names the person who is signed in, and "the person who runs this" where nobody is known; the old code wrote Nat (#60)
- `hub/sync` at `["when all are in"].reports[session=a1000000-0000-4000-8000-000000000004].text`: the hub names the person who is signed in, and "the person who runs this" where nobody is known; the old code wrote Nat (#60)
- `hub/sync` at `["what main was told"][1][1]`: the hub names the person who is signed in, and "the person who runs this" where nobody is known; the old code wrote Nat (#60)
- `hub/sync` at `["what main was told"][3][0]`: the hub names the person who is signed in, and "the person who runs this" where nobody is known; the old code wrote Nat (#60)
- `hub/tree` at `body.nodes`: a person's own chat is no checkout of the bot: the old code put a line 'to all' into it, where they read it, and carried their words to main, which stands behind no fence (#42)
- `hub/tree` at `body.report`: a person's own chat is no checkout of the bot: the old code put a line 'to all' into it, where they read it, and carried their words to main, which stands behind no fence (#42)
- `hub/sync` at `["what main was told"][0][0]`, right: `[purrbot sync <sync> → Alpha main] 2 worktree reports for: "What is left?"`: a person's own chat is no checkout of the bot: the old code put a line 'to all' into it, where they read it, and carried their words to main, which stands behind no fence (#42)
- `hub/sync` at `["what main was told"][2][0]`, right: `2. a1000000 · session a1000000 · testbox · purrbot · error`: a person's own chat is no checkout of the bot: the old code put a line 'to all' into it, where they read it, and carried their words to main, which stands behind no fence (#42)

### plugins

- `plugins/library` at `body.plugins[id=thclaws]`: thClaws is part of the server, not a plugin with a process of its own
- `plugins/maw-run` at `body`, right: `{"ok":true,"code":0,"output":"hello there 2\n","error":""}`: the old server looks for plugin-host.ts in the wrong folder, so no maw plugin ran
- `plugins/maw-run-fails` at `body`, right: `{"ok":false,"code":3,"output":"hello fail\n","error":""}`: the old server looks for plugin-host.ts in the wrong folder, so no maw plugin ran
- `plugins/maw-bad-name`: a name that is none is a 404, as on every other route; the old answer did not fit its own schema and became a 500
- `plugins/engine-off` at `["a turn on it"]`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: the turn runs
- `plugins/engine-off` at `["a turn that names none"]`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: the turn runs
- `plugins/engine-off` at `["a turn on it then"]`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: the turn runs
- `plugins/engine-off` at `["its models"].status`, right: `200`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: so its models are listed
- `plugins/engine-off` at `["its models"].body`: which models the list names is thClaws' own
- `plugins/engine-off` at `engines.body[id=thclaws].kind`, right: `builtin`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: it stays built in
- `plugins/engine-off` at `engines.body[id=thclaws].ready`, right: `true`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: it stays ready
- `plugins/engine-off` at `engines.body[id=thclaws].note`, right: `an open agent in Rust, on GLM; it runs inside this server`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: what each engine says about itself
- `plugins/engine-off` at `engines.body[id=omp].note`, right: `oh-my-pi through its SDK: one host for all turns, approval cards`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: what each engine says about itself
- `plugins/engine-off` at `["on, but its program is not there"].body[id=thclaws].kind`, right: `builtin`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: it stays built in
- `plugins/engine-off` at `["on, but its program is not there"].body[id=thclaws].ready`, right: `true`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: it stays ready
- `plugins/engine-off` at `["on, but its program is not there"].body[id=thclaws].note`, right: `an open agent in Rust, on GLM; it runs inside this server`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: what each engine says about itself
- `plugins/engine-off` at `["on, but its program is not there"].body[id=omp].note`, right: `oh-my-pi through its SDK: one host for all turns, approval cards`: thClaws is part of the server, not a plugin to switch off; the group engine-plugin asks the same of a plugin's engine: what each engine says about itself
- `plugins/engine-off` at `*body[id=thclaws].on`: thClaws has no switch in the plugin library, so no "on"
- `plugins/engine-off` at `*body[id=*].status`: each engine says its own version here

### brain

- `brain/search-without-maw`: notes are searched inside the server, maw is not needed; the brain of the test home has no such words in it (#23)
- `brain/search-without-maw` at `body.ms`: how long the search took (#23)
- `brain/build-without-maw`: a brain is built inside the server, maw is not needed (#23)
- `brain/build-without-maw` at `body.points`: how the notes are cut is the server's own business (#23)
- `brain/build-without-maw` at `body.log`: what the build prints is the server's own (#23)
- `brain/build-streamed-without-maw` at `events`: a brain is built inside the server, maw is not needed: its own lines, then done (#23)

### debug

- `debug/a-request-first`: a session is there from the first question on; the old server knew an engine's session only after somebody had asked for the list

### data

- `data/a-team-file-that-is-broken` at `the export`, right: `200`: one broken file must not take the whole export with it

### edges

- `edges/teams#POST /api/workspaces/demo-team/room-out` at `body[0].did`, right: `no awake member on this machine`: rooms are made over herdr's socket: the program herdr-room is not needed, so what is missing is somebody awake (#49)
- `edges/lists-and-limits#GET /api/sessions?dir={home}/Code/github.com/demo-org/alpha-oracle/` at `body`: a folder with a slash behind it is the same folder: its omp session is in the list too
- `edges/sessions#[mai] POST /api/sessions/a1000000-0000-4000-8000-000000000003/rename`: the old code could rename only Claude Code's transcripts; a thClaws or omp session takes a name too
- `edges/sessions#POST /api/sessions/a1000000-0000-4000-8000-000000000004/fork`: an engine that can copy a session may fork it; the old code could copy only Claude Code's
- `edges/sessions#POST /api/sessions/a1000000-0000-4000-8000-000000000005/fork` at `body.error`, right: `thClaws no longer has this session, so it cannot be copied. It can still be read.`: an engine that can copy a session may fork it; the old code could copy only Claude Code's
- `edges/sessions#POST /api/sessions/a1000000-0000-4000-8000-000000000003/fork-herdr`: a person's chat runs only fenced: no pane takes it over, whoever asks (#51)
- `edges/sessions#POST /api/sessions/a1000000-0000-4000-8000-000000000003/summon`: a person's chat runs only fenced: no pane takes it over, whoever asks (#51)
- `edges/sessions#POST /api/sessions/a1000000-0000-4000-8000-000000000003/keep`: a person's chat runs only fenced: no pane takes it over, whoever asks (#51)
- `edges/sessions#POST /api/sessions/a1000000-0000-4000-8000-000000000005/fork-herdr` at `body.error`, right: `no herdr session is running`: thClaws and omp sessions run in herdr too, opened by their own engine; the old code knew Claude Code's only (#51)
- `edges/sessions#POST /api/sessions/a1000000-0000-4000-8000-000000000001/fork-herdr {"target":"testbox:default"}` at `body.error`, right: `herdr session "default" is not running: start it in herdr first`: thClaws and omp sessions run in herdr too, opened by their own engine; the old code knew Claude Code's only (#51)
- `edges/sessions#POST /api/sessions/a1000000-0000-4000-8000-000000000001/fork-herdr {"hsession":"nosuch"}` at `body.error`, right: `herdr session "nosuch" is not running: start it in herdr first`: thClaws and omp sessions run in herdr too, opened by their own engine; the old code knew Claude Code's only (#51)
- `edges/sessions#POST /api/sessions/a1000000-0000-4000-8000-000000000005/summon` at `body.error`, right: `thClaws has nothing of this session yet: write to it here first`: thClaws and omp sessions run in herdr too, opened by their own engine; the old code knew Claude Code's only (#51)
- `edges/sessions#POST /api/sessions/a1000000-0000-4000-8000-000000000005/keep` at `body.error`, right: `thClaws has nothing of this session yet: write to it here first`: thClaws and omp sessions run in herdr too, opened by their own engine; the old code knew Claude Code's only (#51)
- `edges/teams#POST /api/workspaces/new {"name":"Local"}` at `body.id`, right: `local-2`: "local" is this computer itself: a team of that name could never be opened
- `edges/teams#POST /api/workspaces/import {"path":"{home}/Code/github.com/demo-org/alpha-oracle"}` at `body.error`, right: `<home>/Code/github.com/demo-org/alpha-oracle is not a file`: said in words; the old answer was the runtime's (EISDIR)
- `edges/teams#PUT /api/bots/icon`: no such folder is a 400, as POST /api/turn answers; the old code answered 500
- `edges/teams#PUT /api/bots/icon?key=x&scope=local` at `status`, right: `400`: a picture over the limit is the asker's mistake; the old code answered 500
- `edges/memory#POST /api/brain/search {"cwd":"{home}/Code/notes","q":"x"}` at `body.error`, right: `no built brain to search in <home>/Code/notes: build it first`: notes are searched inside the server, maw is not needed (#23)
- `edges/memory#POST /api/brain/search {"cwd":"{home}/Code/github.com/demo-org/alpha-oracle","q":""}`: notes are searched inside the server, maw is not needed (#23); nothing asked finds nothing
- `edges/memory#POST /api/brain/search {"cwd":"{home}/Code/github.com/demo-org/alpha-oracle"}`: notes are searched inside the server, maw is not needed (#23); nothing asked finds nothing
- `edges/plugins-and-panes#POST /api/plugins/hello-maw undefined` at `body`, right: `{"ok":true,"code":0,"output":"hello\n","error":""}`: the old server looks for plugin-host.ts in the wrong folder, so no maw plugin ran
- `edges/people#[ada] PUT /api/users/u_ada000000001 {"role":"user"}`: the last admin cannot shut everybody out, themselves included; the old server let them
- `edges/people#[ada] PUT /api/users/u_ada000000001 {"status":"blocked"}`: the last admin cannot shut everybody out, themselves included; the old server let them
- `edges/people#[ada] DELETE /api/users/u_ada000000001`: the last admin cannot shut everybody out, themselves included; the old server let them
- `edges/plugins-and-panes#GET /api/herdr/targets`: no herdr on this machine means no panes, as GET /api/herdr says; the old code answered 500 with the runtime's own words
- `edges/plugins-and-panes#GET /api/herdr/layout?session=e5000000-0000-4000-8000-00000000dead`: no herdr on this machine means no panes, as GET /api/herdr says; the old code answered 500 with the runtime's own words
- `edges/teams#POST /api/workspaces/check {"path":"{home}/Code/github.com/demo-org/demo-charter"}` at `body.lines`, right: `1`: a long run is not only for Claude Code here: an engine may have a terminal of its own (thClaws and omp have), and one without is still warned of (#27)
- `edges/a-sync-of-nobody` at `body.ask`: the hub names the person who is signed in, and "the person who runs this" where nobody is known; the old code wrote Nat (#60)

### chains

- `chains/a-members-model` at `["on its own engine"].model`, right: `zai/glm-4.7`: the model that answers, and not the engine's name
- `chains/a-line-to-all-worktrees` at `sent`: a person's own chat is no checkout of the bot: the old code put a line 'to all' into it, where they read it, and carried their words to main, which stands behind no fence (#42)

### engine-plugin

- `engine-plugin/kept` at `headers.etag`: the messages of every engine's session have a version, so the page is told 304; the old code gave one only to Claude Code's (#22)
- `engine-plugin/still-to-read` at `headers.etag`: the messages of every engine's session have a version, so the page is told 304; the old code gave one only to Claude Code's (#22)
- `engine-plugin/status` at `body.engine`, right: `Cats`: an engine goes by its name; what brought it is not part of it
- `engine-plugin/status` at `body.dest`, right: `cats (the engine's own provider)`: where a model's calls go is as far as its name says
- `engine-plugin/status` at `body.creds`, right: `[]`: the GLM key is not what this engine ran on: it is named only for a model of Z.ai
- `engine-plugin/fork` at `body.error`, right: `a Cats session: Cats cannot copy a session. Keep chatting here.`: every engine says itself whether it can copy a session
- `engine-plugin/summon` at `body.error`, right: `Cats has no terminal of its own: this session goes on in the chat only`: every engine says itself whether it has a terminal (#51)
- `engine-plugin/kept` at `*.model`, right: `Cats`: an engine that names no model goes by its own name
- `engine-plugin/in-the-list` at `body[sessionId=<cat-chat>].tag`, right: `purrbot:night-notes:notes`: a chat in a member's own folder is that member's: it carries its tag, so the team's History lists it (#59)
