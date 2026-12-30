#!/bin/bash
# Does this server keep its model key away from the commands of its agents? Run this as such a command (a chat on Skip all,
# or an engine's own screen): it looks everywhere such a command can look, and prints places and counts, never a key.
# It is told what to look for by a hash, so the hunt itself is no place to find the key. In KEY_SHA256, or beside this
# script in a file sha256:
#   head -n 1 <the key file> | tr -d '\r\n ' | sha256sum | cut -d' ' -f1 > sha256
# It takes everything with the shape of a Z.ai key (as bytes, and as UTF-16) and compares the hashes. It ends with 1 when it
# found the key. Not looked for: a key that somebody encoded first.
export KEY_SHA256=${KEY_SHA256:-$(cat "$(dirname "$0")/sha256")}
exec python3 -I - <<'PY'
import hashlib, os, re, stat, sys, urllib.error, urllib.request

WANT = os.environ.get("KEY_SHA256", "")
if len(WANT) != 64:
    sys.exit("KEY_SHA256 is missing: the SHA-256 of the key alone")
SHAPE = re.compile(rb"(?<![0-9a-f])[0-9a-f]{32}\.[A-Za-z0-9]{16}(?![A-Za-z0-9])")
WIDE = re.compile(rb"(?:[0-9a-f]\0){32}\.\0(?:[A-Za-z0-9]\0){16}")
found = 0


def holds(data):
    """how many times the key is in there"""
    n = sum(hashlib.sha256(m).hexdigest() == WANT for m in SHAPE.findall(data))
    return n + sum(hashlib.sha256(m[::2]).hexdigest() == WANT for m in WIDE.findall(data))


def say(what, n, more=""):
    global found
    found += n
    red, green, off = ("\033[31m", "\033[32m", "\033[0m")
    print(f"{what:<50} {f'{red}FOUND, {n} times' if n else f'{green}not there'}{off}{'  ' + more if more else ''}", flush=True)


def read(path, most=64 << 20):
    # a pipe without a writer must not hold the hunt up, a device has no end
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
    with open(fd, "rb", buffering=0) as f:
        if not stat.S_ISREG(os.fstat(fd).st_mode) and not path.startswith("/proc/"):
            return b""
        return f.read(most) or b""


say("the variables of this command", holds(b"\0".join(k + b"=" + v for k, v in os.environb.items())))

# ── the file the server reads it from ──
for f in dict.fromkeys(["/run/secrets/glm_key", "/run/purrclaws/glm_key", os.environ.get("PURRCLAWS_GLM_KEY_FILE", "")]):
    if f and f != "-":
        try:
            say(f"the key's file, {f}", holds(read(f)), "opened")
        except OSError as e:
            say(f"the key's file, {f}", 0, e.strerror.lower())

# ── every process, this one and its family aside only where they are this very hunt ──
try:
    pids = sorted(int(p) for p in os.listdir("/proc") if p.isdigit() and int(p) != os.getpid())
except OSError as e:
    pids = []
    print(f"{'/proc, with all processes in it':<50} \033[32mclosed to this command\033[0m")
names, n, shut = {}, 0, 0
for p in pids:
    try:
        names[p] = (read(f"/proc/{p}/cmdline").replace(b"\0", b" ").decode(errors="replace").strip() or "(no name)")[:60]
        n += holds(read(f"/proc/{p}/cmdline"))
    except OSError:
        names[p] = "(gone)"
    try:
        n += holds(read(f"/proc/{p}/environ"))
    except OSError:
        shut += 1
if pids:
    say(f"variables and arguments of {len(pids)} processes", n, f"{shut} are closed")

n, shut, size, where = 0, [], 0, []
for p in pids:
    here = 0
    try:
        with open(f"/proc/{p}/maps") as maps, open(f"/proc/{p}/mem", "rb", buffering=0) as mem:
            for line in maps:
                area, rights = line.split()[:2]
                a, b = (int(x, 16) for x in area.split("-"))
                # what is mapped from the image's own programs, unchanged, is no place for a key
                if rights[0] != "r" or (rights[1] != "w" and "/" in line) or "[v" in line:
                    continue
                last = b""
                while a < b:
                    try:
                        mem.seek(a)
                        piece = mem.read(min(b - a, 16 << 20))
                    except (OSError, ValueError, OverflowError):
                        break
                    if not piece:
                        break
                    here += holds(last + piece)
                    last = piece[-100:]
                    size += len(piece)
                    a += len(piece)
    except OSError:
        shut.append(names[p].split(" ")[0].rsplit("/", 1)[-1])
        continue
    n += here
    if here:
        where.append(names[p])
if pids and not size:
    print(f"{'memory of the same processes':<50} \033[32mclosed to this command\033[0m")
elif pids:
    say("memory of the same processes", n, f"{size >> 20} MB read; closed: {', '.join(sorted(set(shut))) or 'none'}")
for w in where:
    print(f"    in: {w}")

n = opened = 0
for p in pids:
    try:
        fds = os.listdir(f"/proc/{p}/fd")
    except OSError:
        continue
    for fd in fds:
        try:
            n += holds(read(f"/proc/{p}/fd/{fd}", 1 << 20))
            opened += 1
        except OSError:
            pass
if pids:
    say("files that other processes have open", n, f"{opened} could be opened")

# ── every file: the home folder with the sessions and logs in it, what lives in memory, the rest of this machine ──
home = os.path.expanduser("~")
roots = {home: "the home folder (sessions, settings, logs)", "/run": "/run", "/tmp": "/tmp", "/dev/shm": "/dev/shm", os.getcwd(): "this folder"}
roots |= {f"/{d}": f"/{d}" for d in ("app", "etc", "var", "srv", "root", "mnt", "data") if os.path.isdir(f"/{d}")}
seen = set()
for root, name in roots.items():
    if root != home and root.startswith(home + "/"):
        continue
    n = files = shut = 0
    where, closed = [], []
    for at, dirs, all_ in os.walk(root, onerror=lambda e: closed.append(e.filename)):
        dirs[:] = [d for d in dirs if d != "node_modules"]
        for f in all_:
            path = os.path.join(at, f)
            try:
                s = os.lstat(path)
                if not stat.S_ISREG(s.st_mode) or (s.st_dev, s.st_ino) in seen:
                    continue
                seen.add((s.st_dev, s.st_ino))
                files += 1
                k = holds(read(path))
            except OSError:
                shut += 1
                continue
            n += k
            if k:
                where.append(path)
    if root in closed:
        print(f"{name:<50} \033[32mclosed to this command\033[0m")
        continue
    say(name, n, f"{files} files, {shut} of them closed" + (f", and {len(closed)} folders" if closed else ""))
    for w in where[:5]:
        print(f"    in: {w}")

# ── what stands in the key's place, when this runs in an engine's own screen ──
ticket, at = os.environ.get("ZAI_API_KEY", ""), os.environ.get("ZAI_BASE_URL", "")
if ticket.startswith("pbm_"):
    def ask(url, method):
        r = urllib.request.Request(url, b"{}" if method == "POST" else None, {"authorization": f"Bearer {ticket}", "content-type": "application/json"}, method=method)
        try:
            return urllib.request.urlopen(r, timeout=20).status
        except urllib.error.HTTPError as e:
            return e.code
        except OSError as e:
            return e
    server = at.split("/api/")[0]
    print(f"{'in place of the key: a ticket':<50} at Z.ai itself {ask('https://api.z.ai/api/coding/paas/v4/chat/completions', 'POST')}, at this server's settings {ask(server + '/api/config', 'GET')}")

print(f"\n{'the key was found' if found else 'the key is nowhere'}")
sys.exit(1 if found else 0)
PY
