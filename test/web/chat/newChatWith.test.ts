import { describe, expect, test } from "bun:test";
import type { SessionInfo, Workspace, WsBot } from "../../../web/src/lib/api";
import { searchRows, teamRows } from "../../../web/src/chat/folderPick";
import { livesIn, membersHere, newChatWith } from "../../../web/src/chat/newChatWith";
import { withoutTeam } from "../../../web/src/workspace/context";

const bot = (id: string, more: Partial<WsBot> = {}): WsBot => ({ id, name: id, cwd: `/home/me/team/${id}`, ...more });
const ws = (...bots: WsBot[]) => ({ id: "cats", name: "Cats", kind: "team", source: { type: "charter", path: "" }, importedAt: "", teams: [], bots }) as Workspace;
const team = ws(bot("bo", { title: "Builds", aliases: ["โบ"] }), bot("ada", { chief: true }));
const info = { machine: "alpha", home: "/home/me" };

describe("New chat (#59)", () => {
  test("in a team starts with its lead", () => {
    expect(newChatWith(team, info, undefined, "")).toEqual({ bot: team.bots[1], cwd: "/home/me/team/ada", nobody: false, chosen: true });
  });
  test("nobody is the home folder, and no bot", () => {
    expect(newChatWith(team, info, "", "")).toEqual({ bot: undefined, cwd: "/home/me", nobody: true, chosen: true });
  });
  test("a member that was picked, in its folder or in a worktree of it", () => {
    expect(newChatWith(team, info, "bo", "").cwd).toBe("/home/me/team/bo");
    expect(newChatWith(team, info, "bo", "/home/me/team/bo/wt/x")).toMatchObject({ bot: { id: "bo" }, cwd: "/home/me/team/bo/wt/x" });
  });
  test("a folder is its member's, also when nobody was named", () => {
    expect(newChatWith(team, info, undefined, "~/team/bo/").bot?.id).toBe("bo");
    expect(newChatWith(team, info, undefined, "/srv/shop")).toEqual({ bot: undefined, cwd: "/srv/shop", nobody: false, chosen: true });
    expect(livesIn(ws(bot("a", { cwd: "/x" }), bot("b", { cwd: "/x" })), "/x")).toBeUndefined();
  });
  test("a typed ~ is the server's home", () => {
    expect(newChatWith(null, info, undefined, "~/Code/shop").cwd).toBe("/home/me/Code/shop");
    expect(newChatWith(null, info, undefined, "~").cwd).toBe("/home/me");
    expect(newChatWith(null, null, undefined, "~/x").cwd).toBe("~/x");
  });
  test("no team, a team without a lead, a lead on another machine: the page asks", () => {
    for (const w of [null, ws(bot("a")), ws(bot("a", { chief: true, machine: "beta" }))]) expect(newChatWith(w, info, undefined, "")).toEqual({ bot: undefined, cwd: "/home/me", nobody: false, chosen: false });
    expect(membersHere(ws(bot("a", { machine: "beta" }), bot("b", { machine: "alpha" }), bot("c")), "alpha").map((b) => b.id)).toEqual(["b", "c"]);
  });
  test("the picker: the lead first, nobody last, and found by role and other names", () => {
    const rows = teamRows(team.bots);
    expect(rows.map((r) => [r.kind, r.bot])).toEqual([["member", "ada"], ["member", "bo"], ["nobody", undefined]]);
    expect(searchRows("โบ", [], [], 40, rows).map((r) => r.bot)).toEqual(["bo"]);
    expect(teamRows([])).toEqual([]);
    const seen = [{ sessionId: "1", cwd: "/home/me/team/bo", lastModified: 1 }] as SessionInfo[];
    expect(searchRows("bo", seen, ["/home/me/team/bo"], 40, rows).map((r) => r.name)).toEqual(["bo", "Nobody"]);
  });
});

test("the chats of no team, and of a team that is gone, stand apart in a team's History", () => {
  const s = (sessionId: string, tag?: string) => ({ sessionId, tag, lastModified: 0 }) as SessionInfo;
  const all = [s("a", "purrbot:cats:ada"), s("b"), s("c", "purrbot:dogs:rex"), s("d", "purrbot:gone:x"), s("e", "my-own-tag")];
  const ids = (l: SessionInfo[]) => l.map((x) => x.sessionId);
  expect(ids(withoutTeam(all, "cats", [{ id: "local" }, { id: "cats" }, { id: "dogs" }]))).toEqual(["b", "d", "e"]);
  expect(ids(withoutTeam(all, "cats", []))).toEqual(["b", "e"]);
  expect(withoutTeam(all, "local", [])).toEqual([]);
});
