import Foundation

/// What a purrclaws server told, and what the pages make of it. They were made for oracles on many computers. Here
///   a workspace stands where a computer stood, and its teams where the herdr sessions stood;
///   a cat is a soul, and each chat with it is one of its bodies. A cat nobody has talked to yet has one body without a chat;
///   a group is a soul with one body, at a place of its own.
/// Nothing in here asks anybody anything.
struct CatHouse: Sendable {
  struct Space: Sendable { var id: String, name: String, bots: [WireBot] }
  /// a chat that was begun here and has no words yet: the server does not know it
  struct Draft: Sendable, Equatable { var id: String, whose: Whose }
  /// whose chat it is: a cat's in its team, or that of a folder that belongs to nobody
  struct Whose: Sendable, Equatable {
    var space: String, place: String, bot: String?, team: String, cwd: String, name: String, about = "", isLead = false
    var key: String { space + " " + (bot ?? cwd) }
  }
  /// The places that are no workspace. (Ids, not words: a pin has them in its name. The pages have the words)
  static let others = "others", rooms = "rooms"
  /// so many chats of a cat stand in its card, and any more that are at work or wait
  static let most = 8

  var spaces: [Space] = []
  var chats: [WireSession] = []
  /// a turn runs in these
  var works: Set<String> = []
  var asks: [WireApproval] = []
  var groups: [WireRoom] = []
  var tasks: [WireTask] = []
  var drafts: [Draft] = []
  /// A chat that was begun here keeps the seat of its draft: whoever looks at it goes on looking at it when the server gives it its id
  var seats: [String: String] = [:]
  /// how far the person has read each chat: when it had changed last by then, ms
  var seen: [String: Double] = [:]

  // ── who there is ──
  var cats: [Whose] { spaces.flatMap { p in p.bots.map { b in Whose(space: p.id, place: p.name, bot: b.id, team: b.team ?? p.name, cwd: b.cwd ?? "/\(p.id)/\(b.id)", name: b.name, about: b.title ?? "", isLead: b.chief == true) } } }
  /// by the mark the server puts on a chat, or else by its folder
  func whose() -> (WireSession) -> Whose {
    let all = cats, byTag = Dictionary(all.map { ("purrbot:\($0.space):\($0.bot!)", $0) }) { a, _ in a }, byFolder = Dictionary(all.map { ($0.cwd, $0) }) { a, _ in a }
    return { s in
      let cwd = OracleStore.trim(s.cwd ?? "/")
      return s.tag.flatMap { byTag[$0] } ?? byFolder[cwd] ?? Whose(space: Self.others, place: Self.others, bot: nil, team: Self.others, cwd: cwd, name: OracleStore.title((Soul.key(cwd) as NSString).lastPathComponent))
    }
  }

  func bodies() -> [Body] {
    let whose = whose(), waits = Dictionary(asks.compactMap { a in a.session.map { ($0, a) } }) { a, _ in a }
    var rows = chats
    // a card may come before the chat it is for is in the list
    for (id, a) in waits where !rows.contains(where: { $0.sessionId == id }) { rows.append(WireSession(sessionId: id, cwd: a.cwd, lastModified: a.at)) }
    var of: [String: (Whose, [WireSession])] = [:]
    for s in rows {
      // what a task or a group's round runs in is no chat of its own: it is there while it works, or waits for the person
      if s.isErrand, !works.contains(s.sessionId), waits[s.sessionId] == nil { continue }
      let w = whose(s)
      of[w.key, default: (w, [])].1.append(s)
    }
    var out: [Body] = []
    for (w, all) in of.values {
      let all = all.sorted { ($1.lastModified, $0.sessionId) < ($0.lastModified, $1.sessionId) }
      for (i, s) in all.enumerated() where i < Self.most || works.contains(s.sessionId) || waits[s.sessionId] != nil {
        let id = s.sessionId, status = waits[id] != nil ? "blocked" : works.contains(id) ? "working" : s.lastModified > (seen[id] ?? 0) ? "done" : "idle"
        out.append(body(id, w, seat: seats[id] ?? id, title: title(s), engine: s.engine, status: status, changed: s.lastModified))
      }
    }
    out += drafts.map { body($0.id, $0.whose, seat: $0.id, title: "", engine: nil, status: "idle", changed: 0) }
    let there = Set(of.keys).union(drafts.map(\.whose.key))
    out += cats.filter { !there.contains($0.key) }.map { w in let id = "new:\(w.space)/\(w.bot!)"; return body(id, w, seat: id, title: "", engine: nil, status: "idle", changed: 0) }
    out += groups.map { g in
      let id = "g:" + g.id, at = g.last?.at ?? g.createdAt, last = g.last.map { Transcript.oneLine(Transcript.plain($0.text), 90) } ?? ""
      return Body(id: id, session: id, account: Account(Self.rooms), user: "", host: Self.rooms, hsession: Self.rooms, pane: id, name: g.name, title: last, agent: "room", status: g.busy != nil ? "working" : at > (seen[id] ?? 0) && g.last != nil ? "done" : "idle", cwd: "/rooms/" + g.id, changed: at)
    }
    return out
  }
  private func body(_ id: String, _ w: Whose, seat: String, title: String, engine: String?, status: String, changed: Double) -> Body {
    Body(id: id, session: id, account: Account(w.space), user: "", host: w.place, hsession: w.team, pane: seat, name: w.name, title: title, agent: engine ?? "", status: status, cwd: w.cwd, changed: changed, isLead: w.isLead, role: w.about)
  }
  private func title(_ s: WireSession) -> String {
    if let t = s.task { return tasks.first { $0.id == t }?.title ?? Transcript.oneLine(s.title, 90) }
    return Transcript.oneLine(s.title, 90)
  }

  func herd() -> Herd {
    var h = Herd()
    for b in bodies() { h.all[b.id] = b; if let n = b.name { h.names[b.soul] = n } }
    return h
  }
  /// each workspace with its teams, also those without anybody; and the two other places where there is somebody
  func places(_ all: [Body]) -> [AccountState] {
    func state(_ id: String, _ name: String, _ teams: [String]) -> AccountState { AccountState(account: Account(id), user: "", host: name, answer: .ok, bodies: all.count { $0.account.target == id }, sessions: teams, kind: .server) }
    var out = spaces.map { p in var had: Set<String> = []; return state(p.id, p.name, p.bots.map { $0.team ?? p.name }.filter { had.insert($0).inserted }) }
    for id in [Self.others, Self.rooms] where all.contains(where: { $0.account.target == id }) { out.append(state(id, id, [id])) }
    return out
  }
  /// what each cat was given to do, by the id of its soul
  var jobs: [Job] {
    let soul = Dictionary(cats.map { ("\($0.space)/\($0.bot!)", Soul.key($0.cwd)) }) { a, _ in a }
    return tasks.map { t in
      Job(id: t.id, title: t.title, detail: t.detail ?? "", state: Job.State(rawValue: t.status) ?? .todo, bot: soul["\(t.workspace)/\(t.bot)"] ?? t.bot, by: t.by, result: t.result == Transcript.noAnswer ? nil : t.result, session: t.sessionId,
          created: Date(timeIntervalSince1970: t.createdAt / 1000), ended: ["done", "failed"].contains(t.status) ? t.finishedAt.map { Date(timeIntervalSince1970: $0 / 1000) } : nil)
    }.sorted { ($1.created, $0.id) < ($0.created, $1.id) }
  }

  // ── a card that waits for a yes, as a question with its answers ──
  /// 1: this once, 2: always in this chat, 3: no, 4: no, and why. The pages have the words for them, and show all of what it wants to run
  static func menu(_ a: WireApproval, said: [String], own: (_ several: Bool) -> String) -> WireMenu {
    if let q = Transcript.question(a.id, a.tool, a.input, at: .now, after: said.count, own: own), case .menu(let words, let options) = q.kind {
      return WireMenu(question: [words], options: options.map { WireAskOption(n: $0.id, label: $0.label, sub: $0.sub, text: $0.takesText ? true : nil) }, card: a)
    }
    return WireMenu(question: [a.id], options: [WireAskOption(n: 1, label: "once"), WireAskOption(n: 2, label: "always"), WireAskOption(n: 3, label: "no"), WireAskOption(n: 4, label: "why", text: true)], card: a)
  }
}
