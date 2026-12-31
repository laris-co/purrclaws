import OracleCore
import OracleKit
import SwiftUI

// The menu of one oracle, wherever it stands (Holding.swift). Held, by a finger or a mouse, its satellites come out round it (Satellites.swift). A right click, or the last of the
// satellites, brings the whole of it as a list: a small card at that spot says whose it is, which other chats it has, and what one can do with it.
// Here is what stands in it and what a press does; how the list looks is in OracleMenuView.swift.

/// one line of it. Every line is about the one place that the menu is about
struct MenuRow: Identifiable, Equatable {
  enum What: String { case chat, fresh, shot, beside, task, model, pin, unpin, unoften, side }
  let what: What, name: String, symbol: String
  var id: String { what.rawValue }
}

@MainActor @Observable final class OracleMenu {
  /// where the oracle stands that was pressed: a face among those at work or at a side, a tile or a row, the head of its card
  enum From { case face, row, card }
  enum Look { case ring, list }
  struct Open: Identifiable, Equatable {
    let id = UUID()
    /// whose it is, and which of its places it is about
    let session: Session, spots: [Spot], from: From
    /// what was pressed, and where on it, in the window
    let box: CGRect, at: CGPoint
    /// a finger holds it, and not a mouse
    let isFinger: Bool
    /// it was held, and may be taken to a side of the window: the menu leaves room for that (TwoZones.swift)
    let isHeld: Bool
    /// ours, as they were when it opened: nothing moves in it while one reads
    let rows: [MenuRow]
    /// round the face, or as a list
    var look = Look.list
    let since = Date.now
    static func == (a: Open, b: Open) -> Bool { a.id == b.id }
  }
  @MainActor final class Lines {
    var at: [String: CGRect] = [:]
    func under(_ p: CGPoint) -> String? { at.first { $0.value.insetBy(dx: 2, dy: 2).contains(p) }?.key }
  }
  private(set) var open: Open? { didSet { isOpen = open != nil } }
  /// for whoever has to stand still meanwhile, and is not to be drawn anew for it
  @ObservationIgnored private(set) var isOpen = false
  /// the line, the place or the word under the pointer, the finger, or the keys
  var over: String?
  /// the finger is up again, or it was a click: it stays until something is chosen
  private(set) var stays = false
  private var hasMoved = false
  /// what came up right under the finger: that means nothing, until it has been somewhere else
  @ObservationIgnored private var came: String?
  /// where the lines stand in the window, for a finger that is down already; and the circle of the satellites
  @ObservationIgnored let spots = Lines()
  var ring: MoonRing? { didSet { if let ring, let open, !hasMoved { came = ring.under(open.at) } } }

  /// so long it takes to come up: nothing is pressed meanwhile
  static let comes = 0.16
  static let mostPlaces = 4

  func begin(_ o: Open) { spots.at = [:]; ring = nil; (over, stays, hasMoved, came) = (nil, false, false, nil); open = o }
  func close() { guard open != nil else { return }; withAnimation(Motion.isLess ? .easeOut(duration: 0.12) : .easeIn(duration: 0.1)) { open = nil }; over = nil }
  /// (a finger trembles: it goes somewhere only when it has gone some way)
  func drag(_ p: CGPoint) {
    guard open != nil, !stays else { return }
    let f = open?.at ?? p, now = under(p)
    if !hasMoved, hypot(p.x - f.x, p.y - f.y) < 16 { return }
    hasMoved = true
    if now != came { came = nil }
    hover(came == nil ? now : nil)
  }
  /// what it was let go over. nil: nowhere, and it stays
  func lift() -> String? {
    guard open != nil, !stays else { return nil }
    stays = true
    return hasMoved && isUp ? over : nil
  }
  var isUp: Bool { open.map { -$0.since.timeIntervalSinceNow > Self.comes } ?? false }
  func hover(_ id: String?) { if over != id { over = id } }
  /// what a finger means that is there. (Of a satellite the direction is enough)
  func under(_ p: CGPoint) -> String? { open?.look == .ring ? ring?.under(p) : spots.under(p) }
  /// as far as it goes: beyond that a finger takes the face along (TwoZones.swift). nil: not all of it is there yet
  var bounds: CGRect? {
    guard isUp else { return nil }
    if let o = ring { return CGRect(x: o.c.x - o.reach, y: o.c.y - o.reach, width: o.reach * 2, height: o.reach * 2) }
    let all = Array(spots.at.values)
    return all.isEmpty ? nil : all.dropFirst().reduce(all[0]) { $0.union($1) }
  }
}

extension Desk {
  // ── it opens ──
  /// look: a hold brings the satellites. (The head of a card has its list, as the button in it)
  func openMenu(_ s: Session, from: OracleMenu.From, box: CGRect, at p: CGPoint, isFinger: Bool? = nil, look: OracleMenu.Look = .list) {
    menu.begin(OracleMenu.Open(session: s, spots: spots(of: s), from: from, box: box, at: p, isFinger: isFinger ?? true, isHeld: taking.held != nil, rows: menuRows(s, from), look: from == .card ? .list : look))
  }
  /// from the satellites to all there is, at the same spot
  func listsMenu() {
    guard let o = menu.open, o.look == .ring else { return }
    menu.begin(OracleMenu.Open(session: o.session, spots: o.spots, from: o.from, box: o.box, at: o.at, isFinger: o.isFinger, isHeld: false, rows: o.rows))
    _ = menu.lift()
  }
  /// (from the card at the side one is in its chat already, and what stood in its head is here)
  private func menuRows(_ s: Session, _ from: OracleMenu.From) -> [MenuRow] {
    let pinned = isPinned(s)
    var all: [MenuRow] = from == .card ? [] : [MenuRow(what: .chat, name: L("แชต", "Chat"), symbol: "bubble.left")]
    if s.space != Place.rooms { all.append(MenuRow(what: .fresh, name: L("แชตใหม่", "New chat"), symbol: "plus.bubble")) }
    // (what one has just taken a picture of is mostly what one wants to say something about)
    all.append(MenuRow(what: .shot, name: L("ส่งแคปล่าสุด", "Send the last shot"), symbol: "camera.viewfinder"))
    // (somebody else is open, and there is room for two)
    if from != .card, fitsTwo, !opened.isEmpty, looked(s) == nil { all.append(MenuRow(what: .beside, name: L("เปิดคู่กัน", "Open beside"), symbol: "rectangle.split.2x1")) }
    if isCat(s) { all.append(MenuRow(what: .task, name: L("ให้งาน", "Give a task"), symbol: Level.tasks.symbol)) }
    // (the satellites have no room for it: there the mark in the head of the chat does it)
    if from == .card, Models.shared.books[s.id] != nil { all.append(MenuRow(what: .model, name: L("เลือกโมเดล", "Choose the model"), symbol: "cpu")) }
    all.append(MenuRow(what: pinned ? .unpin : .pin, name: pinned ? L("เลิกปัก", "Unpin") : L("ปักหมุด", "Pin"), symbol: pinned ? "pin.slash" : "pin"))
    if from != .card, !pinned, isOften(s) { all.append(MenuRow(what: .unoften, name: L("เอาออกจากที่คุยบ่อย", "Not one I talk to a lot"), symbol: "rectangle.portrait.and.arrow.right")) }
    if from == .card, hasSides { all.append(MenuRow(what: .side, name: L("ย้ายไปอีกฝั่ง", "To the other side"), symbol: looked(s)?.edge == .left ? "sidebar.right" : "sidebar.left")) }
    return all
  }
  /// it is in a team, and can be given tasks
  func isCat(_ s: Session) -> Bool { !Place.isLoose(s.space) }
  /// "Solis", or "Solis · what the chat is about" where it has several
  func addressed(_ o: OracleMenu.Open) -> String {
    let name = names[o.session.id] ?? o.session.soul
    guard o.spots.count > 1, let p = o.spots.first(where: { $0.id == o.session.id }) else { return name }
    return "\(name) · \(p.what)"
  }

  // ── a press ──
  /// by the id of a line, of a place ("spot:…"), or "tell"
  func chooses(_ id: String) {
    guard let o = menu.open, menu.isUp else { return }
    if let p = o.spots.first(where: { "spot:" + $0.id == id }) { menu.close(); seek = nil; return reads(p.session) }
    if id == "places" { menu.close(); return seeks(names[o.session.id] ?? o.session.soul) }
    if id == "list" { return listsMenu() }
    guard let r = o.rows.first(where: { $0.id == id }) else { return }
    menu.close()
    seek = nil
    switch r.what {
    case .chat: reads(o.session)
    case .fresh: begins(with: o.session)
    case .beside: beside(o.session)
    case .task: giving.to = soul(o.session); giving.isOpen = true
    case .model: reads(o.session); looked(o.session)?.wantsModel = true
    case .pin, .unpin: withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.2)) { pin(o.session, r.what == .pin) }
    case .unoften: withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.2)) { let k = soul(o.session); for p in oftens where soul(p.session) == k { files.forgetsTalks(p.session.spot) } }
    case .side: if let w = looked(o.session) { shift(w) }
    case .shot:
      reads(o.session)
      looked(o.session)?.takesLastShot(reach)
    }
  }
  /// an empty chat with the same cat, at once: the first words make it one
  func begins(with s: Session) {
    Task {
      do {
        let b = try await reach.open(Folder(path: s.cwd, used: 0, name: names[s.id] ?? ""), of: s.space)
        read(b); looked(b)?.focus.call()
      } catch { told = Told(face: face(s), who: names[s.id] ?? s.soul, what: Say.problem(error.localizedDescription), undo: nil) }
    }
  }
  private func reads(_ s: Session) { read(s); looked(s)?.toChat() }
  /// a card at a side of a window that has room for both sides
  private var hasSides: Bool { corner.isBeside }

  // ── keys ──
  enum MenuKey: Equatable { case up, down, left, right, take, escape, letter(Character) }
  /// true: it was one of the menu's
  func menuKey(_ k: MenuKey) -> Bool {
    guard let o = menu.open else { return false }
    if o.look == .ring, let ring = menu.ring { ringKey(k, o, ring); return true }
    let rows = o.rows, ids = rows.map(\.id), places = o.spots.count > 1 ? placeIDs(o) : []
    switch k {
    case .escape: menu.close()
    case .up, .down:
      let at = menu.over.flatMap { ids.firstIndex(of: $0) }
      menu.hover(ids[at.map { min(ids.count - 1, max(0, $0 + (k == .down ? 1 : -1))) } ?? (k == .down ? 0 : ids.count - 1)])
    // (along its chats)
    case .left, .right:
      guard !places.isEmpty else { break }
      let at = menu.over.flatMap { places.firstIndex(of: $0) }
      menu.hover(places[at.map { min(places.count - 1, max(0, $0 + (k == .right ? 1 : -1))) } ?? places.firstIndex(of: "spot:" + o.session.id) ?? 0])
    // (nothing is chosen at first, and then it is what a click on the oracle would do, never whatever happens to stand on top)
    case .take: chooses(menu.over ?? (ids.contains("chat") ? "chat" : ids[0]))
    case .letter(let c):
      let want = Letters(String(c)), at = menu.over.flatMap { ids.firstIndex(of: $0) } ?? -1
      if let n = (1...rows.count).map({ (at + $0 + rows.count) % rows.count }).first(where: { Letters(rows[$0].name).fits(want)?.how == 0 }) { menu.hover(ids[n]) }
    }
    return true
  }
  /// round the face an arrow goes to the one in its direction
  private func ringKey(_ k: MenuKey, _ o: OracleMenu.Open, _ ring: MoonRing) {
    func go(_ x: CGFloat, _ y: CGFloat) { if let id = ring.next(menu.over, x, y) { menu.hover(id) } }
    switch k {
    case .escape: menu.close()
    case .up: go(0, -1)
    case .down: go(0, 1)
    case .left: go(-1, 0)
    case .right: go(1, 0)
    case .take: chooses(menu.over ?? "chat")
    case .letter(let c):
      let all = satellites(o), own = all.deeds + all.places, ids = ring.moons.map(\.id), want = Letters(String(c)), at = menu.over.flatMap { ids.firstIndex(of: $0) } ?? -1
      if let id = (1...ids.count).map({ ids[(at + $0 + ids.count) % ids.count] }).first(where: { id in own.first { $0.id == id }.map { Letters($0.name).fits(want)?.how == 0 } ?? false }) { menu.hover(id) }
    }
  }
  /// the chips that stand there: up to four, and the way to the others
  func placeIDs(_ o: OracleMenu.Open) -> [String] { o.spots.count > OracleMenu.mostPlaces ? o.spots.prefix(OracleMenu.mostPlaces).map { "spot:" + $0.id } + ["places"] : o.spots.map { "spot:" + $0.id } }
}
