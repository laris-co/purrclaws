"""A host with no omp in it: it speaks the lines of src/wire.rs and plays what the prompt says. For tests/fake.rs."""
import json
import os
import signal
import subprocess
import sys
import threading
import time

out_lock = threading.Lock()
state = {"keys": {}, "keys_told": 0, "models": 0, "cancelled": [], "asks": {}, "stop": {}, "seq": 0, "door": None}


def write(text):
    try:
        sys.stdout.write(text)
        sys.stdout.flush()
    except OSError:
        os._exit(1)  # nobody reads any more: python itself would wait for its own buffer


def say(o):
    with out_lock:
        write(json.dumps(o) + "\n")


def ev(turn, e, **more):
    say({"t": "ev", "turn": turn, "e": e, **more})


def done(turn, stop="end", **more):
    say({"t": "done", "turn": turn, "stop": stop, "usage": {"input": 7, "output": 3, "cacheRead": 2, "cacheWrite": 1}, "steps": 2, "cost": 0.5, "apiMs": 40, **more})
    say({"t": "closed", "turn": turn})


def ask(turn, tool, kind, given, call, name=None):
    with out_lock:
        state["seq"] += 1
        n = state["seq"]
    e = threading.Event()
    state["asks"][n] = [e, None]
    say({"t": "ask", "turn": turn, "ask": n, "tool": tool, "name": name, "kind": kind, "input": given, "call": call})
    e.wait()
    return state["asks"][n][1]


def play(o):
    t, p = o["turn"], o["prompt"]
    word = p.split()[0]
    stop = state["stop"][t]
    if word == "hello":
        ev(t, "thinking", text="hm")
        for w in ("Hello ", "there"):
            ev(t, "text", text=w)
        done(t)
    elif word == "order":  # what it was told, back as text
        ev(t, "text", text=json.dumps(o))
        done(t)
    elif word == "env":
        ev(t, "text", text="\n".join(f"{k}={v}" for k, v in os.environ.items()) + "\n" + " ".join(sys.argv))
        done(t)
    elif word == "ask":  # ask <tool> <kind>
        _, tool, kind, *name = p.split(maxsplit=3)
        a = ask(t, tool, kind, {"path": "x"}, "call-1", *name)
        ev(t, "result", id="call-1", ok=a["ok"], output="it ran" if a["ok"] else f"denied: {a.get('why')}", images=[{"mediaType": "image/png", "data": "AAAA"}] if a["ok"] else [])
        done(t)
    elif word == "hang":
        ev(t, "tool", id="long", name="bash", input={})
        stop.wait()
        done(t, "cancelled")
    elif word == "deaf":  # Stop does not reach it
        ev(t, "text", text="on ")
    elif word == "stuck":  # the whole process stands still
        ev(t, "text", text="soon ")
        # nothing wakes it when the test is gone before it killed it: somebody else has to look
        me = os.getpid()
        subprocess.Popen(["sh", "-c", f"while kill -0 {parent} && kill -0 {me}; do sleep 1; done 2>/dev/null; kill -9 {me} 2>/dev/null"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        os.kill(me, signal.SIGSTOP)
    elif word == "die":
        ev(t, "tool", id="c", name="bash", input={})
        ev(t, "text", text="and then ")
        time.sleep(0.2)
        print(f"out of luck with {state['keys'].get('zai')}", file=sys.stderr, flush=True)
        os.kill(os.getpid(), signal.SIGKILL)
    elif word == "flood":
        ev(t, "text", text="here it comes")
        while not stop.is_set():
            ev(t, "text", text="x" * 1_000_000)
    elif word == "endless":  # one line that never ends
        with out_lock:
            while True:
                write("x" * 1_000_000)
    elif word == "garbage":
        with out_lock:
            sys.stdout.write("Welcome to omp!\n\n{\"t\":\"tomorrow\"}\n{broken\n")
        ev(99999, "text", text="for nobody")
        ev(t, "text", text="fine")
        done(t)
    elif word == "disorder":
        ev(t, "result", id="never-started", ok=True, output="?")
        ev(t, "tool", id="a", name="read", input={})
        ev(t, "tool", id="a", name="read", input={})
        ev(t, "result", id="a", ok=True, output="1")
        ev(t, "result", id="a", ok=True, output="2")
        ev(t, "tool", id="b", name="read", input={})
        done(t)
        ev(t, "text", text="after the end")
        done(t)
    elif word == "error":
        done(t, "failed", error=f"401 for key {state['keys'].get('zai')}")
    elif word == "limit":
        done(t, "limit")
    elif word == "told":  # what reached it besides this turn
        ev(t, "text", text=json.dumps({"pid": os.getpid(), "keys_told": state["keys_told"], "models": state["models"], "cancelled": state["cancelled"], "zai": state["keys"].get("zai", "")[-3:], "own": o.get("key"), **({"zai_is": state["keys"].get("zai"), "door": state["door"]} if state["door"] else {})}))
        done(t)
    elif word == "spin":  # a command of the agent, and a host that stands still: neither sees that the server is gone
        # before that one: a command that ended and left a program in the background (`server > log 2>&1 &`)
        ended = subprocess.Popen(["sh", "-c", "sleep 300 >/dev/null 2>&1 & echo $! > omp-left.pid"], start_new_session=True, cwd=o["cwd"])
        say({"t": "cmd", "turn": t, "pid": ended.pid, "on": True})
        ended.wait()
        say({"t": "cmd", "turn": t, "pid": ended.pid, "on": False})
        c = subprocess.Popen(["sleep", "300"], start_new_session=True, cwd=o["cwd"])
        say({"t": "cmd", "turn": t, "pid": c.pid, "on": True})
        for name, pid in (("omp-command", c.pid), ("omp-host", os.getpid())):
            with open(os.path.join(o["cwd"], name + ".pid"), "w") as f:
                f.write(str(pid))
        os.kill(os.getpid(), signal.SIGSTOP)
    elif word == "command":  # a command of the agent, in its own process group
        c = subprocess.Popen(["sleep", "300"], start_new_session=True)
        say({"t": "cmd", "turn": t, "pid": c.pid, "on": True})
        ev(t, "text", text=str(c.pid))
        time.sleep(0.3)
        os.kill(os.getpid(), signal.SIGKILL)


parent = os.getppid()
mode = sys.argv[1] if len(sys.argv) > 1 else ""
if mode == "never":
    print("no SDK here", file=sys.stderr, flush=True)
    sys.exit(4)
if mode == "chatty":  # more than a pipe holds, and a line without an end, before it is ready
    for n in range(4000):
        print(f"loading part {n} of something with a long name", file=sys.stderr)
    sys.stderr.write("x" * 3_000_000)
    sys.stderr.flush()
for line in sys.stdin:
    o = json.loads(line)
    t = o["t"]
    if t == "init":
        state["keys"], state["door"] = o["keys"], o.get("door")
        if mode == "broken":
            say({"t": "broken", "error": f"omp's SDK did not load: bad key {o['keys']['zai']}"})
            sys.exit(3)
        if mode == "slow":  # until the test lets it, or is gone
            while not os.path.exists("../load"):
                if os.getppid() != parent:
                    sys.exit(1)
                time.sleep(0.02)
        say({"t": "ready", "version": "0.0.1", "ms": 1})
    elif t == "keys":
        state["keys"] = o["keys"]
        state["keys_told"] += 1
    elif t == "run":
        state["stop"][o["turn"]] = threading.Event()
        threading.Thread(target=play, args=(o,), daemon=True).start()
    elif t == "cancel":
        state["cancelled"].append(o["turn"])
        if o["turn"] in state["stop"]:
            state["stop"][o["turn"]].set()
    elif t == "answer":
        w = state["asks"].get(o["ask"])
        if w:
            w[1] = o
            w[0].set()
    elif t == "ping":
        with open("../pings", "a") as f:
            f.write("x")
        say({"t": "reply", "id": o["id"], "ok": True})
    elif t == "models":
        state["models"] += 1
        names = ["openai/gpt", "zai/glm-4.5", "zai/glm-5.4"]
        say({"t": "reply", "id": o["id"], "ok": [{"value": n, "displayName": n.split("/")[1]} for n in names]})
    elif t == "fork":
        say({"t": "reply", "id": o["id"], "ok": o["to"]} if mode != "nofork" else {"t": "reply", "id": o["id"], "error": "no"})
