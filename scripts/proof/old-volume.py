"""Does everything somebody made with one server survive the change to another image over the same volume (#13)?

    python3 -I scripts/proof/old-volume.py make <address> <pairing token> <file>     fill a server, write down what it answers
    python3 -I scripts/proof/old-volume.py look <address> <pairing token> <file>     ask the next one the same

`make` asks the model twice, one short question per engine. The address is the server's (http://127.0.0.1:4747).
"""
import json, sys, urllib.error, urllib.request

todo, base, token, file = sys.argv[1:5]


def call(method, path, body=None, headers=None):
    """status and answer; a stream of lines becomes a list"""
    h = {"content-type": "application/json", "authorization": f"Bearer {token}", **(headers or {})}
    r = urllib.request.Request(base + path, method=method, headers={k: v for k, v in h.items() if v}, data=None if body is None else json.dumps(body).encode())
    try:
        with urllib.request.urlopen(r, timeout=180) as a:
            status, text = a.status, a.read().decode()
    except urllib.error.HTTPError as e:
        status, text = e.code, e.read().decode()
    try:
        return status, json.loads(text)
    except ValueError:
        try:
            return status, [json.loads(l) for l in text.splitlines() if l.strip()]
        except ValueError:
            return status, text[:300]


def ok(method, path, body=None, headers=None):
    status, v = call(method, path, body, headers)
    if status >= 300:
        sys.exit(f"{method} {path}: {status} {json.dumps(v)[:400]}")
    return v


def chat(cwd, engine, words, session=None):
    ev = ok("POST", "/api/turn", {"prompt": words, "cwd": cwd, "engine": engine, "sessionId": session})
    done = [e for e in ev if e["type"] == "result"]
    if not done or done[-1]["isError"]:
        sys.exit(f"{engine}: {json.dumps(ev[-2:])[:500]}")
    texts = [b["text"] for e in ev if e["type"] == "assistant" for b in e["blocks"] if b["type"] == "text"]
    return done[-1]["sessionId"], texts[-1].strip()


def words(session):
    """what a talk shows: who said what, without the thinking"""
    v = ok("GET", f"/api/sessions/{session}")
    rows = v if isinstance(v, list) else v["messages"]
    return [[m["role"], b["text"]] for m in rows for b in m["blocks"] if b["type"] == "text"]


def seen(kept):
    """everything a person would miss"""
    teams = [w for w in ok("GET", "/api/workspaces") if w["kind"] != "local"]
    s = {"teams": [[w["name"], w["bots"]] for w in teams]}
    s["members"] = {w["id"]: [[b["name"], b.get("engine"), b.get("cwd")] for b in ok("GET", f"/api/workspaces/{w['id']}")["bots"]] for w in teams}
    s["settings"] = {k: v for k, v in ok("GET", "/api/config").items() if v is not None}
    p = ok("GET", "/api/prefs")
    s["prefs"] = {k: p.get(k) for k in ("pinnedFolders", "pinnedSessions", "model")}
    s["people"] = sorted([u["login"], u["role"], u["status"]] for u in ok("GET", "/api/users"))
    s["mai signs in"] = call("POST", "/api/auth/login", {"login": "mai", "password": "a long password"}, {"authorization": ""})[0]
    s["mai's API token"] = call("GET", "/api/me", None, {"authorization": f"Bearer {kept['token']}"})[1].get("login")
    s["rooms"] = [[r["name"], [m["text"] for m in ok("GET", f"/api/rooms/{r['id']}")["messages"]]] for r in ok("GET", "/api/rooms?workspace=" + kept["ws"])]
    t = ok("GET", "/api/tasks?workspace=" + kept["ws"])
    s["tasks"] = [[x["title"], x["status"]] for x in (t if isinstance(t, list) else t["tasks"])]
    row = {r["sessionId"]: r for r in ok("GET", "/api/sessions?limit=200")}
    for name, sid in kept["chats"].items():
        s[f"chat on {name}"] = [row.get(sid, {}).get("summary"), words(sid)]
    return s


if todo == "make":
    ws = next(w for w in ok("GET", "/api/workspaces") if w.get("source", {}).get("type") == "charter")
    team = ok("GET", f"/api/workspaces/{ws['id']}")
    home = {b["name"].lower(): b["cwd"] for b in team["bots"]}
    ids = {b["name"].lower(): b["id"] for b in team["bots"]}
    kept = {"ws": ws["id"], "chats": {}}
    for engine, bot in (("thclaws", "siam"), ("omp", "supha")):
        kept["chats"][engine] = chat(home[bot], engine, "Remember the number 47 for me. Answer with one word: ok")[0]
    ok("PUT", "/api/config", {"defaultPermission": "acceptEdits", "engine": "omp", "orphanSeconds": 77})
    ok("PUT", "/api/prefs", {"pinnedFolders": ["/home/purr/garden"], "pinnedSessions": [kept["chats"]["thclaws"]]})
    ok("POST", "/api/workspaces/new", {"name": "Garden"})
    invite = ok("POST", "/api/users/invite", {"login": "mai", "name": "Mai", "role": "user"})["link"].split("invite=")[1]
    ok("POST", "/api/auth/invite", {"token": invite, "password": "a long password"}, {"authorization": ""})
    # an API token of hers: with her own cookie
    r = urllib.request.Request(base + "/api/auth/login", method="POST", headers={"content-type": "application/json"}, data=json.dumps({"login": "mai", "password": "a long password"}).encode())
    cookie = urllib.request.urlopen(r).headers["set-cookie"].split(";")[0]
    kept["token"] = ok("POST", "/api/me/tokens", {"name": "phone"}, {"authorization": "", "cookie": cookie})["token"]
    ok("POST", "/api/tasks", {"workspace": ws["id"], "bot": ids["siam"], "title": "Water the basil"})
    room = ok("POST", "/api/rooms", {"workspace": ws["id"], "members": [ids["siam"], ids["supha"]], "name": "Kitchen"})
    ok("POST", f"/api/rooms/{room['id']}/messages", {"text": "Who has the key?"})
    kept["seen"] = seen(kept)
    json.dump(kept, open(file, "w"), indent=1, ensure_ascii=False)
    print(json.dumps(kept["seen"], indent=1, ensure_ascii=False))
else:
    kept = json.load(open(file))
    now, bad = seen(kept), 0
    # who answers in a room answers later than `make` looks: what was there must be there still, first
    now["rooms"] = [[n, m[: len(w[1])]] for (n, m), w in zip(now["rooms"], kept["seen"]["rooms"])]
    for k, was in kept["seen"].items():
        same = now.get(k) == was
        bad += not same
        print(f"{'✓' if same else '✗'} {k}" + ("" if same else f"\n    was {json.dumps(was, ensure_ascii=False)[:900]}\n    now {json.dumps(now.get(k), ensure_ascii=False)[:900]}"))
    team = {b["name"].lower(): b["cwd"] for b in ok("GET", f"/api/workspaces/{kept['ws']}")["bots"]}
    for engine, bot in (("thclaws", "siam"), ("omp", "supha")):
        sid, said = chat(team[bot], engine, "Which number did I ask you to remember? Answer with the number only.", kept["chats"][engine])
        good = "47" in said and sid == kept["chats"][engine]
        bad += not good
        print(f"{'✓' if good else '✗'} the talk goes on with {engine}: {said[:80]!r}")
    sys.exit(1 if bad else 0)
