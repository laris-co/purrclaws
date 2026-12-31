// Terminal view: the session's own engine in a terminal (`thclaws --resume <id>`, `omp --resume <id>`), rendered by ghostty-web
// (Ghostty's VT parser in WASM, the web sibling of the libghostty Heeler uses on iOS).
import { FitAddon, Ghostty, Terminal } from "ghostty-web";
import { Power, RotateCcw, TerminalSquare } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { report } from "../lib/telemetry";
import { engineProgram } from "../lib/engines";
import { t } from "../lib/i18n";
import { wsUrl } from "../lib/host";
import { LOOK, NEW_FRAME } from "../lib/look";

// the Claude look (c · 05 Terminal): the terminal sits in a rounded card under the top bar, with a quieter bar
const CLAUDE = NEW_FRAME && LOOK !== "purple";

type Status =
  | { s: "connecting" }
  | { s: "live"; fresh: boolean; command: string }
  | { s: "exited"; code: number }
  | { s: "takenover" }
  | { s: "closed"; reason: string };

// the server's words for a terminal it refused; null when it would open it now, or does not answer at all
async function whyNot(address: string): Promise<string | null> {
  try {
    const r = await fetch(address);
    const said = r.status === 401 || r.ok ? null : ((await r.json()) as { error?: string }).error;
    // it is only sorry that this is no WebSocket
    return said && said !== "upgrade failed" ? said.replace(/[\x00-\x1f]/g, " ") : null;
  } catch {
    return null;
  }
}

const THEMES = {
  dark: { background: "#121110", foreground: "#e8e6e3", cursor: "#e8892b", selectionBackground: "#5a3a1e" },
  light: { background: "#171513", foreground: "#ebe8e4", cursor: "#e8892b", selectionBackground: "#5a3a1e" },
  claude: { background: "#0f0f0f", foreground: "#ececec", cursor: "#ececec", selectionBackground: "#3a3a3a" },
};

export function TerminalView({
  sessionId,
  cwd,
  dark,
  inject,
  onInjected,
  pane,
  auth,
  model,
  engine,
  workspace,
  bot,
}: {
  sessionId: string | null;
  cwd: string;
  dark: boolean;
  pane?: string | null; // live in herdr: attach to that pane instead of starting the engine
  auth?: string;
  model?: string; // applied when the engine starts here; an attached or running one keeps its own
  engine?: string; // the engine of the session, or the one a new session here starts on
  workspace?: string; // a team-workspace bot: its soul and model go to the new session
  bot?: string;
  inject: string | null; // text from the composer, sent once (Heeler's Composer -> Send)
  onInjected: () => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const sock = useRef<WebSocket | null>(null);
  const screenRef = useRef<Terminal | null>(null);
  const [status, setStatus] = useState<Status>({ s: "connecting" });
  const [generation, setGeneration] = useState(0);
  const [takeover, setTakeover] = useState(false);

  useEffect(() => {
    let disposed = false;
    let term: Terminal | null = null;
    let fit: FitAddon | null = null;
    (async () => {
      // a WebAssembly instance of its own for each terminal: one shared instance gives a new terminal the memory of the last
      // one unwiped, and that one's text showed in the blank parts of this one's screen
      const vt = await Ghostty.load();
      if (disposed || !host.current) return;
      term = new Terminal({
        ghostty: vt,
        fontSize: 13,
        fontFamily: 'ui-monospace, "SF Mono", Menlo, monospace',
        cursorBlink: true,
        theme: CLAUDE ? THEMES.claude : dark ? THEMES.dark : THEMES.light,
      });
      fit = new FitAddon();
      term.loadAddon(fit);
      term.open(host.current);
      screenRef.current = term;
      fit.fit();
      fit.observeResize();
      const q = new URLSearchParams({ cwd, cols: String(term.cols), rows: String(term.rows) });
      if (sessionId) q.set("session", sessionId);
      if (pane) q.set("pane", pane);
      if (pane && takeover) q.set("takeover", "1");
      if (auth) q.set("auth", auth);
      if (model) q.set("model", model);
      if (engine) q.set("engine", engine);
      if (workspace && bot) {
        q.set("workspace", workspace);
        q.set("bot", bot);
      }
      const address = `/api/term?${q}`;
      const ws = new WebSocket(wsUrl(address));
      ws.binaryType = "arraybuffer";
      let opened = false;
      ws.onopen = () => (opened = true);
      sock.current = ws;
      setStatus({ s: "connecting" });
      ws.onmessage = (e) => {
        if (typeof e.data !== "string") {
          const bytes = new Uint8Array(e.data);
          term?.write(bytes);
          return;
        }
        const m = JSON.parse(e.data);
        report(`ws.${m.type}`, m, sessionId);
        if (m.type === "attached") setStatus({ s: "live", fresh: m.fresh, command: String(m.command) });
        else if (m.type === "exit") setStatus({ s: "exited", code: m.code });
        else if (m.type === "takenover") setStatus({ s: "takenover" });
      };
      ws.onclose = (e) => {
        report("ws.close", { code: e.code, reason: e.reason }, sessionId);
        // never opened: the server said no, and a browser does not tell a page why. The same address without a WebSocket does
        if (!opened) void whyNot(address).then((why) => !disposed && why && term?.write(`\x1b[31m${why}\x1b[0m\r\n`));
        setStatus((cur) => (cur.s === "live" || cur.s === "connecting" ? { s: "closed", reason: e.reason || "disconnected" } : cur));
      };
      term.onData((data) => ws.readyState === WebSocket.OPEN && ws.send(JSON.stringify({ type: "input", data })));
      term.onResize(({ cols, rows }) => ws.readyState === WebSocket.OPEN && ws.send(JSON.stringify({ type: "resize", cols, rows })));
      term.focus();
    })();
    return () => {
      disposed = true;
      // leaving the Terminal view ends this program (or detaches from the herdr pane), so Chat is the
      // only writer again; a page reload instead reattaches within the server's 30 s grace
      const ws = sock.current;
      if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "end" }));
      ws?.close();
      sock.current = null;
      screenRef.current = null;
      fit?.dispose();
      term?.dispose();
    };
  }, [sessionId, cwd, generation, pane, takeover]); // theme, environment, model: read once when this terminal starts

  useEffect(() => {
    if (!inject) return;
    const ws = sock.current;
    if (ws?.readyState === WebSocket.OPEN) {
      // pasted, not typed: a message with several lines arrives as one piece (thClaws would send each line by itself)
      screenRef.current?.paste(inject);
      // a separate Enter after a short pause, so the program takes it as a key and not as a part of the text
      setTimeout(() => ws.readyState === WebSocket.OPEN && ws.send(JSON.stringify({ type: "input", data: "\r" })), 60);
    }
    onInjected();
  }, [inject, onInjected]);

  const end = () => sock.current?.send(JSON.stringify({ type: "end" }));
  const program = engineProgram(engine) ?? engine ?? "";
  const command = status.s === "live" ? status.command : pane ? `herdr agent attach ${pane}` : sessionId ? `${program} --resume ${sessionId}` : program;
  const bar = (
    <div className={CLAUDE ? "flex h-10 shrink-0 items-center gap-2.5 border-b border-[#222] bg-[#141414] pr-2 pl-3.5" : "flex h-10 shrink-0 items-center gap-3 border-b border-white/10 px-4 text-[13px] text-[#b9b4ad]"}>
      <TerminalSquare size={15} className={CLAUDE ? "shrink-0 text-[#9a9a9a]" : "text-[#e8892b]"} />
      {/* the Claude look shows a session id as its first 8 characters, as everywhere else in that look */}
      <span className={CLAUDE ? "truncate font-mono text-[12.5px] leading-4 text-[#b3b3b3]" : "truncate font-mono text-[12px]"} title={CLAUDE ? command : undefined}>
        {CLAUDE ? command.replace(/\b([0-9a-f]{8})-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/g, "$1") : command}
      </span>
      <span className={`ml-auto flex items-center ${CLAUDE ? "gap-2.5" : "gap-2"}`}>
        <StatusPill status={status} />
        {status.s === "live" && (
          <button
            type="button"
            onClick={end}
            className={CLAUDE ? "flex items-center gap-1.5 rounded-lg border border-[#333] px-2.5 sp-py-5 text-[13px] leading-4 text-[#d6d6d6] hover:bg-white/5" : "flex items-center gap-1.5 rounded-md px-2 py-1 text-[12px] text-[#d8d3cc] hover:bg-white/10"}
          >
            <Power size={13} /> {pane ? t("Detach") : t("End")}
          </button>
        )}
        {pane && status.s === "exited" && !takeover && (
          <button
            type="button"
            onClick={() => setTakeover(true)}
            title={t("herdr gives the terminal to one viewer at a time; take it from the other one")}
            className={CLAUDE ? "rounded-lg border border-[#333] px-2.5 sp-py-5 text-[13px] leading-4 text-[#f0b35a] hover:bg-white/5" : "rounded-md px-2 py-1 text-[12px] text-[#f3c48e] hover:bg-white/10"}
          >
            {t("Take over")}
          </button>
        )}
        {status.s !== "live" && status.s !== "connecting" && (
          <button
            type="button"
            onClick={() => setGeneration((g) => g + 1)}
            className={CLAUDE ? "flex items-center gap-1.5 rounded-lg bg-[#ededed] px-2.5 sp-py-5 text-[13px] leading-4 font-medium text-black hover:bg-white" : "flex items-center gap-1.5 rounded-md bg-[#e8892b] px-2.5 py-1 text-[12px] font-medium text-[#1c1107] hover:bg-ginger-hover"}
          >
            <RotateCcw size={13} /> {status.s === "takenover" ? t("Take back") : t("Reconnect")}
          </button>
        )}
      </span>
    </div>
  );
  const screen = (
      <div className="relative min-h-0 flex-1">
        <div ref={host} className={`absolute inset-0 overflow-hidden ${CLAUDE ? "sp-px-18 pt-3.5 pb-3" : "px-3 pt-2"}`} />
      </div>
  );
  return CLAUDE ? (
    <div className="flex min-h-0 flex-1 flex-col px-5 pt-1">
      <div className="flex min-h-0 flex-1 flex-col overflow-clip rounded-xl border border-[#262626] bg-[#0f0f0f]">
        {bar}
        {screen}
      </div>
    </div>
  ) : (
    <div className="flex min-h-0 flex-1 flex-col bg-term">
      {bar}
      {screen}
    </div>
  );
}

function StatusPill({ status }: { status: Status }) {
  const map: Record<Status["s"], [string, string]> = {
    connecting: [t("Connecting"), "bg-white/10 text-[#d8d3cc]"],
    live: [t("Live"), "bg-[#2f4a2a] text-[#a6e39a]"],
    exited: [t("Exited"), "bg-white/10 text-[#d8d3cc]"],
    takenover: [t("Open in another tab"), "bg-[#4a3520] text-[#f3c48e]"],
    closed: [t("Disconnected"), "bg-[#4a2624] text-[#f5aaa3]"],
  };
  const [label, cls] = map[status.s];
  const extra = status.s === "exited" ? ` · ${t("code @n", { "@n": status.code })}` : status.s === "live" && status.fresh ? ` · ${t("started")}` : "";
  if (CLAUDE) {
    // c · 05: a soft pill with a small square dot; "started" (a new one, not an attach) moves to the tooltip
    const tone = { connecting: "#9a9a9a", live: "#5fc48a", exited: "#9a9a9a", takenover: "#f0b35a", closed: "#f07a72" }[status.s];
    return (
      <span title={label + extra} className="flex items-center gap-1.5 rounded-full px-2.5 sp-py-3 text-[12.5px] leading-4 font-medium tabular" style={{ color: tone, backgroundColor: `${tone}1a` }}>
        <span className="size-[7px] shrink-0 rounded-sm" style={{ backgroundColor: tone }} />
        {status.s === "exited" ? label + extra : label}
      </span>
    );
  }
  return <span className={`rounded-full px-2 py-0.5 text-[11px] font-medium tabular ${cls}`}>{label + extra}</span>;
}
