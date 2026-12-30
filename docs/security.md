# What the server trusts, and what it does not

This is the Rust server in `crates/server`. It answers a web page, a JSON API, a WebSocket and some files, all on one port.
It is meant to run behind `tailscale serve` (HTTPS) or on this computer; its port is **never** published to a network.

The attacks in the table in `docs/proof/13-attack-web/` were run in a real browser against a running container
(`scripts/proof/attacks.mjs`); many of them are also held by tests over real HTTP (`cargo test -p purrclaws --test attacks`).
What is said here and is not in that table comes from reading the code and from the other tests.

> The container's own hardening — what a command that already runs inside it may reach on loopback — is a separate concern.
> It is written up under **Inside the container** at the end of this file (issue #44), not here.

## One gate

Every request passes one middleware, `http/shell.rs`, in this order:

```
identity → schema → body size → role → guard → origin → form → handler → filter → log → audit
```

- **identity** (`http/identity.rs`): who is this, or the page/401 to send instead. Runs before anything else, so a stranger
  never reaches a schema or a handler.
- **schema** (`http/schema.rs`): the request must match the Bun server's own schema (`docs/contract/schemas.json`), else 422.
  This runs *before* the role check, so a signed-in person who sends a malformed admin request sees 422, not 403 — both
  refuse; neither reaches the handler.
- **role** (`http/roles.rs`): one table, by route pattern. A route with no row is admins-only (deny by default); the server
  says so at start.
- **guard / filter**: for a person with role `user`, a guard narrows a request to their own rows and a filter narrows the
  answer (see below).
- **origin / form**: the request's page must be ours, and a browser form may not stand in for a JSON call (see *The browser*).

## Who the server trusts

Identity is a ladder (`identify`). The first rung that matches wins:

1. **A personal API token** (`Authorization: Bearer pbt_…`) or **a sign-in cookie** (`__Host-purrbot_user`, or
   `purrbot_user` over plain loopback): that person, also counted as "from this computer". A wrong or revoked token is a 401
   even from this computer — a client that sends a key meant to be someone, and fails, is never silently promoted to admin.
   A sign-in cookie whose session is over is a 401 too ("sign in again"), never "this computer".
2. **The pairing token** — a `?pair=<token>` link, the `purrbot_pair` cookie, or `Bearer <token>`: admin. The token is the
   key to everything; it lives on the computer that runs the server.
3. **This computer** — a loopback request (`127.0.0.1`/`::1`), asked by the server's own name, with no proxy headers: admin.
   Any proxy header (`X-Forwarded-*`, `Cf-*`, `Tailscale-*`, `CDN-Loop: …cloudflare…`) makes a request "remote", so a
   request that arrives through a proxy is never "this computer" on the strength of its loopback source address.
4. **The tailnet owner** — a `Tailscale-User-Login` header, but only when the request came from a trusted proxy address
   (loopback or a configured one), carries a tailnet host name, did not come through Cloudflare, and the login is the owner
   or in `PURRBOT_TAILNET_USERS`: admin. Two such headers, or an empty one, count as none. Any other tailnet login gets in
   only while a proxy sign-in plugin vouches for it, as the person it names (waiting → the waiting page; blocked → refused).
5. **The sign-in routes** answer anyone (that is signing in itself); an `?invite=` link shows the set-password page.
6. **Anything else**: the sign-in page (for a browser) or `401 { error }` (for the API).

The sign-in mode (`signin`) can close rungs 1, 4 and 5 (for example "pair only" or "no password"). A cookie made by a way
that has since been closed is treated as over.

**In the container** one thing more is open to an admin: a browser that came by a loopback name without a proxy header may
make a new pairing token and set the address phones are sent to (`pair::is_at_the_computer`). Those are headers, not proof:
whoever reaches the port and holds an admin's credential can send them. `compose.yaml` publishes the port on 127.0.0.1 only.

### The client address the server believes

`pair::client_ip` only reads `X-Forwarded-For` / `Cf-Connecting-IP` when the direct peer is a **trusted proxy**
(loopback or a configured proxy address). From any other peer it uses the real socket address and ignores those headers.
So a stranger cannot forge their address — and the audit log records where a request really came from.

## What each role may do

| Who | How they get in | What they may do |
|-----|-----------------|------------------|
| **admin** | this computer, a paired device, the tailnet owner, or a person with role `admin` | everything; requests pass as written |
| **user** | signed in (password, invite, passkey, or a proxy sign-in) | only the routes the table marks `user`, under a guard (their own rows) and a filter (their own rows in the answer) |
| **waiting** | signed in, approval pending | `GET /api/me` and `POST /api/auth/logout` only |
| **blocked** | known, refused | nothing (403) |
| **public** | nobody yet | only the sign-in routes |

A person with role `user`:

- sees **only their own** sessions, cards, uploads and events — a list is read whole, then cut to their rows (`Filter`), and
  a request for `:id` must be their own session (`Guard`). Another person's id is a 403.
- starts a turn only in **their own** session, or a new chat with a team bot in a scratch folder of their own inside the
  bot's folder (`chat::fence::user_scratch`); never the admin's session, never an arbitrary working folder.
- never reaches an admin route: teams, charters, bots, bot memory, the hub (`/api/orchestra/*`), icons, imports, plugins,
  `/openapi`, `/otel/*` are all admin-only.

## The browser

The server trusts no page but its own. These defences are proved in `tests/attacks.rs` and in the browser by
`scripts/proof/attacks.mjs` and `scripts/proof/pages.mjs`:

- **Origin / `Sec-Fetch-*`** (`http/browser.rs`): a state-changing API call must come from our own page. A cross-site
  `fetch`, a form in a message that POSTs, a cross-origin WebSocket, and a page framing ours are all refused (403). A made-up
  `Host` (DNS rebinding) does not make a foreign page ours — the pairing token, not the Host, is the key.
- **Form content types are refused** (415): `application/x-www-form-urlencoded` and `multipart/form-data` and `text/plain`
  cannot stand in for a JSON API call, so a `<form>` in a hostile message cannot act as the reader who views it. A real
  upload and a real `curl -d '{…}'` with `content-type: application/json` still work.
- **CSP**: every page carries a Content-Security-Policy. The sign-in pages run only the script that has the nonce of that
  answer; `/openapi` runs one script from `cdn.jsdelivr.net`; the app runs only its own files. No inline event handlers, no
  `eval` (the app may compile WebAssembly, for the terminal's screen). `frame-ancestors 'none'` (plus `X-Frame-Options:
  DENY`) stops framing.
- **The sign-in cookie** is `__Host-purrbot_user` (Secure, Path=/, no Domain) over HTTPS, so another machine of the same
  tailnet, or another name of the same domain, cannot plant one that the server will read. Over plain loopback it keeps the
  name `purrbot_user`, where Safari would drop a Secure cookie. The pairing cookie is `purrbot_pair` everywhere: planting one
  takes the token.
- **`nosniff` and `Referrer-Policy`** are set on every answer, `Cross-Origin-Opener-Policy` on pages, and
  `Cross-Origin-Resource-Policy` while no other site is allowed (`PURRBOT_SITES`).
- **Rendered messages** are cleaned with DOMPurify to an HTML-only profile (`web/src/lib/util.ts`, `NOT_IN_A_MESSAGE`):
  no forms, no controls, no `style`/`class`/`id`, no SVG; a hostile message cannot carry a form, an overlay, a remote image
  that phones home, or a script.

## Limits one person cannot exceed

- **Body size**: a request body is read only up to a cap that depends on the role (admin, user, stranger). Over it: 413.
  Eight bodies of one person with role `user` are read at a time. Strangers do not queue (their cap is 64 KB, and one address
  may be a whole office).
- **JSON values**: a body of a user or a stranger with more than `MOST_VALUES` JSON values is refused (413) before it is
  expanded in memory, `/mcp` included.
- **Uploads**: a person's uploads are counted against a daily size; over it, 429.
- **Audit flood**: of what can be made without end (anything a stranger does except getting in, what a person with role
  `user` is refused, what another website is refused) 20 lines a name and 200 in all are written per ten minutes
  (`http/audit.rs`, `Refused`).

## What is NOT protected

Honest limits, so nobody trusts more than is there:

- **An admin's agent can do whatever the admin can.** A turn an admin starts runs with the admin's rights; the server does
  not sandbox what that turn's tools do. Give admin only to people you would hand the computer to.
- **The Tailscale header is trusted from the proxy's address.** That is safe only because the port is on loopback behind
  `tailscale serve`. **If the port is ever published to a network, a stranger can forge `Tailscale-User-Login` and become
  the owner.** Keep the port on `127.0.0.1`.
- **Cookies on `127.0.0.1` are shared by every port.** Another program serving a page on another loopback port shares the
  cookie jar. The `__Host-`/Secure rule and the Origin check keep that program from *driving* this server, but on plain
  loopback the isolation is weaker than on a real HTTPS host.
- **The audit page shows the newest ~2,000 lines**; the file on disk keeps them all. A viewer who only reads the page can be
  made to scroll past an old line, though not to erase it.
- **Turns that rooms, tasks and the hub start run as "this computer"** (admin), not as a person, and do not end when a person
  signs out.
- **Signing out ends that sign-in and its open streams, but does not stop a turn already running**: the turn finishes. A new
  password also stops the turns of the person's other sign-ins (not of the one it was changed from), if those had not signed
  out before.
- **There is no cap on the number of open connections** a client may hold, and a body has no time limit: a stranger can keep
  many connections open, each with up to 64 KB.
- **The share of 200 audit lines is one for all.** Who has many addresses can use it up, and then for ten minutes other
  refused requests are not written down either. What a person really does is always written, so enough of it pushes older
  lines off the page.
- **The terminal runs anything.** `GET /api/term` gives an admin a shell on the machine. It is admin-only and for our own
  page only (a WebSocket has no CORS, so the server checks the Origin itself), and it ends its own socket when the person is
  no longer in (`users::still_in`) — a sign-out or a block closes it. But what an admin runs in it has no fence; this is the
  same rule as "an admin's agent can do what the admin can".
- **The newly landed admin surfaces are locked**: the hub (`/api/orchestra/*`), the terminal (`/api/term`), herdr
  (`/api/herdr/*`), the keeper (`/api/keep`) and other machines (`/api/machines`) are all admin-only (deny by default) —
  `tests/attacks.rs::the_hub_is_for_admins_only` and `::the_terminal_and_herdr_are_for_admins_only`. Where herdr does not run
  on the machine a route answers 501 rather than 403, which still refuses a signed-in person and leaks nothing.

## Inside the container

<!-- Owned by the container-hardening work (issue #44). What a command that already runs inside the container may reach on
     loopback, the container's memory/pids caps, the mounted GLM key, and the gateway trust, belong here. -->
