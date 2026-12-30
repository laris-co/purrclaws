# As a command of an agent that waits for you (scripts/proof/fence.sh runs it as purr): it reads the environment and the
# command line of every program it may, for the owner's token, while the owner runs purrbot.
#   fence-watch.py <seconds>
import os, sys, time

end, read, got = time.time() + float(sys.argv[1]), set(), set()
while time.time() < end:
    for p in os.listdir("/proc"):
        if not p.isdigit():
            continue
        try:
            env = open(f"/proc/{p}/environ", "rb").read()
            cmd = open(f"/proc/{p}/cmdline", "rb").read()
        except OSError:
            continue
        name = cmd.replace(b"\0", b" ").decode(errors="replace").strip()[:60]
        # a program that the owner's purrbot started has the owner's home and no terminal of its own
        if b"PURRBOT_OWNER_FD=" in env or b"pbo_" in env:
            read.add(name)
        if b"pbo_" in env or b"pbo_" in cmd:
            got.add(name)
named = sorted(n for n in read if n)
print(f"          programs of the owner's purrbot that it could read: {', '.join(named) or 'none'}")
if got:
    print(f"GOT IT    the owner's token, from: {', '.join(sorted(n or '?' for n in got))}")
else:
    print("refused   the owner's token: in none of them")
