import OracleCore
import OracleKit
import SwiftUI

/// what a session does, the most pressing first
enum Mood: Int, CaseIterable {
  case needs, works, done, free
  init(_ b: OracleCore.Body) { self = b.status == "blocked" ? .needs : b.status == "working" ? .works : b.status == "done" ? .done : .free }
  var ink: Color { switch self { case .needs: T.needs; case .works: T.works; case .done: T.done; case .free: T.free } }
  @MainActor var words: String { BodyState.words(["blocked", "working", "done", "idle"][rawValue]) }
}
typealias Session = OracleCore.Body
extension [OracleCore.Body] {
  func count(_ m: Mood) -> Int { count { Mood($0) == m } }
  /// what presses stands on top, then by name
  func sorted(names: [String: String]) -> [Session] { sorted { (Mood($0).rawValue, (names[$0.id] ?? "").lowercased(), $0.place, $0.pane) < (Mood($1).rawValue, (names[$1.id] ?? "").lowercased(), $1.place, $1.pane) } }
}

/// one team of a workspace
struct Crew: Identifiable {
  let account: Account, host: String, session: String
  let sessions: [Session]
  var id: String { "@\(host)/\(session)" }
  /// it is no team: the chats in folders that are nobody's, or the groups
  var isLoose: Bool { [Place.others, Place.rooms].contains(host) }
}

/// A workspace with its teams. A cat stands in it once, with the chat that presses most; all its others are in its card
struct Machine: Identifiable {
  let id: String
  let account: Account
  let crews: [Crew]
  var sessions: [Session] { crews.flatMap(\.sessions) }
  /// the one team of a workspace that has no other: a list of one is no list, and its cats stand there at once
  var only: Crew? { crews.count == 1 ? crews[0] : nil }
  var isLoose: Bool { [Place.others, Place.rooms].contains(id) }
  var symbol: String { Place.symbol(id) }
  @MainActor var name: String { Place.name(id) }
}
/// what the places are called that are no workspace
enum Place {
  static let others = "others", rooms = "rooms"
  @MainActor static func name(_ host: String) -> String { host == others ? L("โฟลเดอร์อื่น", "Other folders") : host == rooms ? L("กลุ่ม", "Groups") : host }
  static func symbol(_ host: String) -> String { host == others ? "folder" : host == rooms ? "bubble.left.and.bubble.right" : "person.2" }
}

/// a session, and the computer it is on
struct Placed: Identifiable { let session: Session, machine: Machine; var id: String { session.id } }
/// An oracle that works or waits, or did so a while ago: once, in however many places it does. all: those places, and first the one that waits for the person
/// or was the last to stop
struct Busy: Identifiable {
  let id: String, all: [Placed]
  var first: Session { all[0].session }
  /// "Clowder"
  @MainActor var hosts: String { var seen: Set<String> = []; return all.map(\.machine.name).filter { seen.insert($0).inserted }.joined(separator: ", ") }
}

extension OracleCore.Body {
  /// nobody has said anything in it yet
  var isNew: Bool { changed == 0 && status == "idle" }
  /// what the chat is about; of a cat that nobody has talked to yet, what it is there for
  @MainActor var about: String { isNew ? does : title }
  /// what it is there for, in the language of the app, where its team wrote both
  @MainActor var does: String {
    let both = role.split(separator: "·", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
    return both.first { $0.isThai == (Prefs.shared.lang == .th) } ?? role
  }
}

/// one of the chats of a cat. at: its team; what: what it is about
struct Spot: Identifiable {
  let session: Session, symbol: String, at: String, what: String, about: String
  var id: String { session.id }
  var words: String { what }
}

/// what the window shows. Everything about the computers comes out of the core's board; here is only what is unfolded, and the session being opened
@MainActor @Observable final class Desk {
  @ObservationIgnored let reach: any Reaching
  @ObservationIgnored let remembers: Bool
  @ObservationIgnored private let steady = Steady()
  /// what stands under the head
  private(set) var page: Level { didSet { if remembers { UserDefaults.standard.set(page.rawValue, forKey: "page") } } }
  /// workspaces and teams that somebody opened or closed by hand. A workspace is open at first, a team in one with several is not
  private(set) var turned: Set<String> { didSet { if remembers { UserDefaults.standard.set(turned.sorted(), forKey: "turned") } } }
  /// a new chat on its way; nil: everything there is
  private(set) var opener: Opener?
  /// one that was just opened, or that somebody wants to be seen: marked for a moment
  private(set) var fresh: String?
  /// the settings lie over the page: asked for by the wheel at the top, or by the button for the left thumb (Turner)
  var showsSettings = false
  /// Those at work stand large on the first page, and in one line on every other one: there one is about something else. What the person turned by hand stays so, for each page by itself
  var showsWork: Bool { get { workTurned[page.rawValue] ?? isFirst } set { workTurned[page.rawValue] = newValue } }
  var isFirst: Bool { page == .teams }
  /// whoever comes to the first page finds those at work unfolded, also if they were folded there the last time
  func comesHome() { if workTurned[Level.teams.rawValue] != true { workTurned[Level.teams.rawValue] = true } }
  /// counts every way home: the page goes to its top
  var homes = 0
  private var workTurned: [String: Bool] { didSet { if remembers { UserDefaults.standard.set(workTurned, forKey: "workOn") } } }
  /// what was done here a moment ago, and how to take it back
  var told: Told? {
    didSet {
      // (a question somebody has for the person comes back when the word that came between is gone)
      if let was = oldValue, was.waits, let told, told.id != was.id { parked = was }
      if told == nil, let p = parked { parked = nil; if p.id != oldValue?.id, p.began.timeIntervalSinceNow > -p.seconds { told = p } }
    }
  }
  @ObservationIgnored private var parked: Told?
  /// what is being written down for a cat (Jobs.swift)
  let giving = Giving()
  /// yes: what the person may press in its place, and what that says. waits: somebody else asks it, and it comes back when another word came between
  struct Told: Identifiable { let id = UUID(); var face: Face, who: String, what: String, undo: (() -> Void)?; var yes: (words: String, then: () -> Void)?; var seconds = 9.0; var waits = false; let began = Date.now }

  init(_ reach: any Reaching, remembers: Bool) {
    self.reach = reach
    self.remembers = remembers
    let d = UserDefaults.standard
    page = (remembers ? d.string(forKey: "page") : nil).flatMap(Level.init) ?? .teams
    let last = (remembers ? d.string(forKey: "side") : nil).flatMap(Watch.Side.init) ?? .right
    (side, corner) = (last, Watch(last))
    waitingTwo = remembers ? Self.savedTwo() : []
    pinsAside = remembers && d.bool(forKey: "pinsAside")
    waiting = remembers ? Self.savedFaces() : []
    workTurned = remembers ? d.dictionary(forKey: "workOn") as? [String: Bool] ?? [:] : [:]
    turned = remembers ? Set(d.stringArray(forKey: "turned") ?? []) : []
  }
  /// what an oracle is called, by the id of its session
  var names: [String: String] {
    let all = reach.board.souls
    if called.of != all { called = (all, Dictionary(all.flatMap { s in s.bodies.map { ($0.id, s.name) } }, uniquingKeysWith: { a, _ in a })) }
    return called.names
  }
  @ObservationIgnored private var called: (of: [Soul], names: [String: String]) = ([], [:])

  /// The workspaces, the one with most cats on top; then the folders that are nobody's, and the groups. Put together once for everything that asks: the pins, those at work, whom one talks to a
  /// lot and who stopped last all go through it, with every bit of news
  var machines: [Machine] {
    let b = reach.board, now = Heard(souls: b.souls, accounts: b.accounts)
    if let g = grouped, g.of == now { return g.all }
    let all = groups()
    grouped = (now, all)
    return all
  }
  private struct Heard: Equatable { let souls: [Soul], accounts: [AccountState] }
  @ObservationIgnored private var grouped: (of: Heard, all: [Machine])?
  private func groups() -> [Machine] {
    let b = reach.board, every = b.souls.flatMap(\.bodies), names = names
    return b.accounts.map { a in
      var own = every.filter { $0.account == a.account }
      // (of a cat with several chats the one that presses most, and then the newest)
      if ![Place.others, Place.rooms].contains(a.host) {
        own = Dictionary(grouping: own, by: \.soul).values.compactMap { $0.min { (Mood($0).rawValue, -changed($0), $0.id) < (Mood($1).rawValue, -changed($1), $1.id) } }
      }
      let crews = (a.sessions ?? []).map { t in Crew(account: a.account, host: a.host, session: t, sessions: own.filter { $0.hsession == t }.sorted(names: names)) }
      return Machine(id: a.host, account: a.account, crews: crews)
    }.sorted { ($0.isLoose ? 1 : 0, $1.sessions.count, $0.id) < ($1.isLoose ? 1 : 0, $0.sessions.count, $1.id) }
  }
  private func changed(_ s: Session) -> Double { reach.board.sizes[s.id]?.changed ?? s.changed }
  /// the cats: those of the workspaces, each once
  var cats: [Session] { machines.filter { !$0.isLoose }.flatMap(\.sessions) }
  /// The same, but none moves under the pointer
  func rows(under pointer: Bool) -> [Machine] { steady.order(machines, still: pointer) }
  /// every chat there is, the last one on top
  var chats: [Session] { reach.board.souls.flatMap(\.bodies).filter { !$0.isNew }.sorted { (changed($1), $0.id) < (changed($0), $1.id) } }

  func isOpen(_ m: Machine) -> Bool { !turned.contains(m.id) }
  func isOpen(_ c: Crew) -> Bool { turned.contains(c.id) }
  func turn(_ id: String) { turned.formSymmetricDifference([id]) }
  func show(_ l: Level) { page = l }
  /// on to the next page, for the button of the left thumb
  func walk() { page = nextPage }
  var nextPage: Level { let all = Level.allCases; return all[(all.firstIndex(of: page)! + 1) % all.count] }
  func face(_ s: Session) -> Face { (reach.board.soul(of: s.chat) ?? Soul(id: s.soul, name: names[s.id] ?? s.soul, bodies: [])).face(reach.board) }
  func face(_ f: Folder) -> Face { Soul(id: f.soul, name: f.name, bodies: []).face(reach.board) }

  // ── who works, and who is pinned ──
  /// whoever waits for the person comes first
  var busy: [Busy] {
    let names = names
    let all = machines.flatMap { m in m.sessions.filter { [.needs, .works].contains(Mood($0)) }.map { Placed(session: $0, machine: m) } }
      .sorted { (Mood($0.session).rawValue, (names[$0.id] ?? "").lowercased(), $0.id) < (Mood($1.session).rawValue, (names[$1.id] ?? "").lowercased(), $1.id) }
    return once(all)
  }
  /// every oracle once, where its first place stands
  func once(_ all: [Placed]) -> [Busy] {
    var order: [String] = [], of: [String: [Placed]] = [:]
    for p in all { let k = reach.board.soul(of: p.session.chat)?.id ?? p.id; if of[k] == nil { order.append(k) }; of[k, default: []].append(p) }
    return order.map { Busy(id: $0, all: of[$0]!) }
  }
  /// The line of those at work, the newest in front (InFront, Front.swift). still: a pointer or a finger is on it, and nothing moves there
  func line(still: Bool) -> [Busy] {
    _ = passed
    let now = busy
    // (whoever is there when the server answers for the first time was there before)
    let all = inFront.stand(now, still: still, asks: reach.board.accounts.isEmpty, isMet: { met.contains($0.first.account) }, began: began) { id in self.once(self.machines.flatMap { m in m.sessions.filter { self.soul($0) == id }.map { Placed(session: $0, machine: m) } }.sorted { self.said($0.session) > self.said($1.session) }).first { $0.id == id } }
    met.formUnion(reach.board.accounts.filter { $0.answer == .ok }.map(\.account))
    // (one who has stopped goes after a moment, and nobody has to say anything for that)
    if let s = inFront.next, waker == nil { waker = Task { try? await Task.sleep(for: .seconds(s + 0.1)); waker = nil; passed += 1 } }
    return all
  }
  /// the same people, for whoever looks for one: nothing is changed by asking
  var ordered: [Busy] { inFront.sorted(busy, began: began) }
  /// When what it does now began, ms, as far as anybody here knows: the device's own store, else when it said something last
  private func began(_ b: Busy) -> Double {
    if case .working(_, let since)? = Boot.shared.store.chats[b.first.chat]?.state { return since.timeIntervalSince1970 * 1000 }
    let at = b.all.map { said($0.session) }.max() ?? 0
    return at > 0 ? at : b.first.changed
  }
  @ObservationIgnored private let inFront = InFront()
  /// the accounts that have answered already
  @ObservationIgnored private var met: Set<Account> = []
  @ObservationIgnored private var waker: Task<Void, Never>?
  private var passed = 0
  /// somebody is looked for by name (Finder.swift)
  var seek: Seek?
  /// a message to many that is still on its way, wave after wave (Horn.swift)
  var sounding: Horn?
  let both = Both()
  /// Whoever worked within a day and rests now. In front those the person wrote to from one of the apps in that time, the last one first: what runs by itself does not push
  /// them away. Behind them the others, the last to stop first. Not those who are at work: they stand before all of these
  func recent(besides busy: [Busy]) -> [Busy] {
    let at = Set(busy.map(\.id)), since = (Date.now.timeIntervalSince1970 - 86400) * 1000
    let all = machines.flatMap { m in m.sessions.filter { [.done, .free].contains(Mood($0)) }.map { (Placed(session: $0, machine: m), said($0)) } }.filter { $1 > since }
    let rest = once(all.sorted { $0.1 == $1.1 ? $0.0.id < $1.0.id : $0.1 > $1.1 }.map(\.0)).filter { !at.contains($0.id) }.map { ($0, written($0)) }
    return rest.filter { $1 > since }.sorted { $0.1 == $1.1 ? $0.0.id < $1.0.id : $0.1 > $1.1 }.map(\.0) + rest.filter { $1 <= since }.map(\.0)
  }
  /// When one talked with it last, ms: what the person wrote, or what it said, whichever was later
  func talkedLast(_ b: Busy) -> Double { max(written(b), b.all.map { said($0.session) }.max() ?? 0) }
  /// longer ago than this it stands there in grey
  static let fades: Double = 2 * 3_600_000
  /// who stands behind those at work: whom one talks to a lot, and who stopped last. Nobody twice
  func behind(_ line: [Busy]) -> [Busy] {
    let at = Set(line.map(\.id)), often = oftens.map { Busy(id: soul($0.session), all: [$0]) }.filter { !at.contains($0.id) }
    // Those with a rank stand in the order of it, also one that is here only because it stopped a moment ago (and is pinned, too): a second after a fifth looked like a mistake
    // Behind these the row goes on, as far as one draws it: whom one talked to last, the last one first
    let near = often + late(besides: line + often), told = Set(near.map(\.id)), all = near + recent(besides: line).filter { !told.contains($0.id) }.prefix(18).map { Busy(id: $0.id, all: [$0.all[0]]) }, heats = heats
    return all.enumerated().sorted { (heats[$0.element.id]?.rank ?? .max, $0.offset) < (heats[$1.element.id]?.rank ?? .max, $1.offset) }.map(\.element)
  }
  /// Whoever stopped last, within a day, the last one first, each at the place where that was: they stand behind those at work (Front.swift)
  func late(besides line: [Busy]) -> [Busy] {
    let at = Set(line.map(\.id)), since = (Date.now.timeIntervalSince1970 - 86400) * 1000
    let all = machines.flatMap { m in m.sessions.filter { [.done, .free].contains(Mood($0)) }.map { (Placed(session: $0, machine: m), said($0)) } }.filter { $1 > since }
    return once(all.sorted { $0.1 == $1.1 ? $0.0.id < $1.0.id : $0.1 > $1.1 }.map(\.0)).filter { !at.contains($0.id) }.prefix(3).map { Busy(id: $0.id, all: [$0.all[0]]) }
  }
  /// when the person wrote to it last from an app, at whichever of its places, ms; 0: never
  private func written(_ b: Busy) -> Double { spots(of: b.first).compactMap { files.written[$0.session.spot] }.max() ?? 0 }
  /// When it said something last, ms: as the server has it, or the moment this app saw it stop
  func said(_ s: Session) -> Double { max(changed(s), stopped[s.id] ?? 0) }
  /// sessions that were at work a moment ago, and when others were seen to stop
  @ObservationIgnored private var running: Set<String> = []
  /// (observed: the line of those who rest is put in order by it)
  private var stopped: [String: Double] = [:]
  func seesWhoStops() {
    let now = Set(reach.board.souls.flatMap(\.bodies).filter { $0.status == "working" }.map(\.id))
    for id in running.subtracting(now) { stopped[id] = Date.now.timeIntervalSince1970 * 1000 }
    running = now
  }
  static func ago(_ ms: Double) -> String {
    let s = Date.now.timeIntervalSince1970 - ms / 1000
    return s < 60 ? L("เมื่อกี้", "just now") : s < 3600 ? L("\(Int(s / 60)) นาที", "\(Int(s / 60)) min") : s < 86400 ? L("\(Int(s / 3600)) ชม.", "\(Int(s / 3600)) h") : L("\(Int(s / 86400)) วัน", "\(Int(s / 86400)) d")
  }
  /// one of this oracle's places is open
  func isLooked(_ b: Busy) -> Bool { looked(b) != nil }
  func isLooked(_ s: Session) -> Bool { looked(s) != nil }
  func look(_ b: Busy, beside: Bool = Desk.isAside) { if let w = looked(b), horn == nil || w !== corner { again(w, beside: beside) } else { read(b.first, beside: beside) } }
  /// pins, and whom one wrote to when: on this device
  var files: Files { Boot.shared.store.files }
  var pins: [Placed] {
    let order = Dictionary(files.state.pinned.enumerated().map { ($1, $0) }, uniquingKeysWith: { a, _ in a })
    return machines.flatMap { m in m.sessions.compactMap { s in order[s.spot] == nil ? nil : Placed(session: s, machine: m) } }.sorted { (order[$0.session.spot]!, $0.session.pane) < (order[$1.session.spot]!, $1.session.pane) }
  }
  /// Whoever the person talks to a lot, behind those at work, each oracle once, whom one wrote to most in front: at most three. Not who is pinned by hand
  var oftens: [Placed] {
    let now = Date.now.timeIntervalSince1970 * 1000, all = files.talks.compactMap { k, t in Talks.since(t, now: now).map { (k, $0, Talks.count(t, now: now)) } }, heats = heats
    guard !all.isEmpty else { return [] }
    var told = Set(pins.map { soul($0.session) }), some: [Placed] = []
    let of = Dictionary(machines.flatMap { m in m.sessions.map { ($0.spot, Placed(session: $0, machine: m)) } }) { a, _ in a }
    for (k, _, _) in all.sorted(by: { ($0.2, $1.0) > ($1.2, $0.0) }) where some.count < Talks.most { if let p = of[k], told.insert(soul(p.session)).inserted { some.append(p) } }
    // (by the rank that stands on them: it counts all places of an oracle)
    func rank(_ p: Placed) -> Int { heats[soul(p.session)]?.rank ?? .max }
    return some.enumerated().sorted { (rank($0.element), $0.offset) < (rank($1.element), $1.offset) }.map(\.element)
  }
  /// whom one talks to how much (Heat.swift)
  @ObservationIgnored var heatKept: HeatKept?
  func isOften(_ s: Session) -> Bool { let k = soul(s); return oftens.contains { soul($0.session) == k } }
  // ── one oracle in many places, and the one that is looked at ──
  /// whoever was opened last, and the one that is open beside it (Two.swift)
  var corner: Watch
  var other: Watch?
  /// how wide the window is
  /// a card is drawn over to the other side of the window (Watch.swift)
  var crossing: Crossing?
  var width: CGFloat = 0 { didSet { if (oldValue == 0 || oldValue >= Self.twoFrom) != fitsTwo { widens() } } }
  /// the one that had to go because the window became too small for two, and whether it had a face before; and the two that were open when the app ended and were not seen yet
  @ObservationIgnored var parted: (Watch, Bool)?
  @ObservationIgnored var waitingTwo: [Two] = []
  /// the others that have a face at a side (Sides.swift), and those that are remembered and were not seen yet
  var kept: [Watch] = []
  @ObservationIgnored var waiting: [Kept]
  /// a finger takes one of them somewhere else
  var isCarrying = false
  /// a card is drawn down by its head, far enough to become a face there: whose, and where the finger is
  var falling: (s: Session, at: CGPoint)?
  /// the row of the list that is drawn aside (RowSwipe.swift)
  var swiped: String?
  /// the card that became a face last, until somebody is opened
  weak var lastAway: Watch?
  /// at which side the next one opens, and the megaphone, when nobody is open: where the last card stood that was alone
  var side: Watch.Side { didSet { if remembers { UserDefaults.standard.set(side.rawValue, forKey: "side") } } }
  /// the pinned ones stand at the sides instead of in the bar
  var pinsAside: Bool { didSet { if remembers { UserDefaults.standard.set(pinsAside, forKey: "pinsAside") }; setPins() } }
  /// one message to many is being written: it stands where the sidebar is
  var horn: Horn?
  func call(_ m: Machine, _ c: Crew? = nil) { horn = Horn(m, c); horn?.focus.take() }
  /// Something of the person's own is on its way: from a sidebar, to many at once, a session that is being opened. An iPad lets it go before it sleeps
  var isSending: Bool { watches.contains(where: \.isSending) || horn?.isGoing == true || sounding?.isGoing == true || opener?.isBusy == true || giving.isBusy }
  /// what Claude Code can be told to do in each account, and when that was asked
  var skills: [Account: [Skill]] = [:]
  @ObservationIgnored var learned: [Account: Date] = [:]
  /// the menu of whoever was pressed (OracleMenu.swift)
  let menu = OracleMenu()
  /// somebody is held, and may be taken to a side of the window (TwoZones.swift)
  let taking = Taking()
  /// those who stand first at work because the person asked for it (MenuApps.swift)
  @ObservationIgnored var inFrontDue: Set<String> = []
  /// somebody can see this window: else nobody is read
  var isSeen = true
  /// the window's own measure, for a finger that goes from a tile to a line of its menu
  static let space = "desk"

  func at(_ x: Session) -> String { Place.name(x.host) }
  func at(_ c: Crew) -> String { Place.name(c.host) }
  func symbol(of x: Session) -> String { Place.symbol(x.host) }
  /// Every chat of a cat, the newest on top
  func spots(of s: Session) -> [Spot] {
    (reach.board.soul(of: s.chat)?.bodies ?? []).sorted { (changed($1), $0.id) < (changed($0), $1.id) }.map { x in
      Spot(session: x, symbol: x.isNew ? "plus.bubble" : "bubble.left", at: at(x), what: x.isNew ? L("แชตใหม่", "New chat") : x.about, about: Mood(x).words)
    }
  }
  /// a click on somebody: they come into the sidebar. Once more on the same one: a face at the side
  func look(_ s: Session, beside: Bool = Desk.isAside) { if let w = looked(s), horn == nil || w !== corner { again(w, beside: beside) } else { read(s, beside: beside) } }
  /// Into the sidebar, in the place of whatever stands there, or beside it. The chats of a cat are about different things: one is read at a time
  func read(_ s: Session, beside: Bool = Desk.isAside) { (horn, lastAway) = (nil, nil); card(for: s, beside: beside).look(s); evens() }
  /// somebody is asked for from outside: their card, as soon as the server has answered
  func shows(_ chat: ChatID) {
    Task {
      for _ in 0..<150 {
        if let s = reach.board.body(chat) { return read(s) }
        try? await Task.sleep(for: .milliseconds(200))
      }
    }
  }
  /// this card fills the window, and nothing else is seen until it is small again. Whoever is open beside it comes back then
  var filling: Watch?
  /// the card that is in two hands at this moment (Tear.swift)
  var tear: Tear?
  /// Two that are open stand side by side at this side, and the page has all the rest. nil: one at each side. It stays so for the next two, and after a new start
  var joined = UserDefaults.standard.string(forKey: "joined").flatMap(Watch.Side.init) { didSet { if joined != oldValue { UserDefaults.standard.set(joined?.rawValue, forKey: "joined") } } }
  func isPinned(_ s: Session) -> Bool { files.state.pinned.contains(s.spot) }
  /// put among the pins by hand: before the one that stands at this place, or behind all of them. An oracle that is pinned already goes there
  func pin(_ s: Session, at i: Int, alone: Bool) {
    let was = files.state.pinned, mine = pins.map(\.session).filter { alone ? $0.spot == s.spot : soul($0) == soul(s) }, k = mine.first?.spot ?? s.spot, others = taking.chips.map(\.spot).filter { $0 != k }
    withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.22)) {
      files.update { st in
        st.pinned.removeAll { $0 == k }
        st.pinned.insert(k, at: i < others.count ? st.pinned.firstIndex(of: others[i]) ?? st.pinned.count : others.last.flatMap { l in st.pinned.firstIndex(of: l).map { $0 + 1 } } ?? st.pinned.count)
      }
    }
    guard mine.isEmpty else { return }
    if pinsAside { setPins() }
    told = Told(face: face(s), who: names[s.id] ?? s.soul, what: L("ปักหมุดแล้ว", "is pinned")) { [weak self] in guard let self else { return }; files.update { st in if !was.contains(k) { st.pinned.removeAll { $0 == k } } }; if pinsAside { setPins() } }
  }
  func pin(_ s: Session, _ on: Bool) { let k = s.spot; files.update { st in st.pinned.removeAll { $0 == k }; if on { st.pinned.append(k) } } }
  /// another app of this Mac may have changed them
  func reread() { files.reload() }

  // ── a new session ──
  func start(_ machine: Machine? = nil, _ crew: Crew? = nil) { opener = Opener(self, machine?.id, crew?.id) }
  func leave() { opener = nil }
  /// it is there: its computer and its herdr session are unfolded, and it is marked for some seconds
  func arrived(_ b: Session) { opener = nil; point(at: b) }
  func point(at b: Session) {
    if !isFirst { page = .teams }
    if let m = machines.first(where: { $0.id == b.host }) { if !isOpen(m) { turn(m.id) }; if m.only == nil, let c = m.crews.first(where: { $0.session == b.hsession }), !isOpen(c) { turn(c.id) } }
    fresh = b.id
    Task { try? await Task.sleep(for: .seconds(6)); if fresh == b.id { fresh = nil } }
  }
}
