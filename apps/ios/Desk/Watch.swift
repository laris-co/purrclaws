import OracleCore
import OracleKit
import SwiftUI

/// Whoever is looked at now. They stand in a sidebar, and the page makes room for it: read there, and written back to. A window too small for both has them over the page
@MainActor @Observable final class Watch: Identifiable {
  nonisolated let id = UUID()
  /// the sidebar, a face at a side of the page, or half of one behind the edge
  enum Stand: String { case open, small, away }
  enum Side: String { case left, right }
  /// at which side of the window its face has its place
  var side: Side
  /// At which side its card stands, and which of the two it is (Two.swift). stays: the person put it there, or opened another one beside it, and whoever comes next leaves it
  var edge: Side
  var slot = 0
  @ObservationIgnored var stays = false
  init(_ side: Side) { (self.side, edge) = (side, side) }

  // ── as a face (Sides.swift) ──
  /// how far down its side, 0 at the top and 1 at the foot
  var high: CGFloat = 1
  /// it has a place at a side, and goes back there when it is no longer open
  var isKept = false
  /// how it stands there
  var rest = Stand.small
  /// Two that were left at the same height: the one that came first stands lower, also when it was open meanwhile
  var came = 0
  /// when it was looked at last, counted: of those that are not pinned only the last ones keep a place (Desk.few)
  @ObservationIgnored private(set) var used = 0
  /// it is there because it is pinned
  var isPin = false
  /// since when the computer does not know it any more
  @ObservationIgnored var gone: Date?
  /// a window as wide as this has room for a sidebar beside the page
  static let roomy: CGFloat = 740
  /// it stands open, and has its own place in a window with room for it
  var isBeside: Bool { session != nil && stand == .open }
  private(set) var session: Session?
  var stand = Stand.open { didSet { if stand == .open { news = 0; word = nil } else { Self.count += 1; used = Self.count; if !isKept { came = Self.count }; (isKept, rest, stays) = (true, stand, false) } } }
  private static var count = 0
  private(set) var talk: [Message] = []

  // ── all its places at once ──
  /// what this cat has to do, in the place of what was said (Jobs.swift)
  var isJobs = false
  func toChat() { isJobs = false }
  /// so far a finger has drawn what is shown under the head, on its way to the tab beside it
  var slide: CGFloat = 0
  @ObservationIgnored var turning = 0
  private static func isRead(_ m: Message) -> Bool {
    m.author == .note ? isCut(m) : !m.text.isEmpty || !m.files.isEmpty || m.failure != nil || m.steps.contains { $0.kind == .tool || $0.kind == .say && $0.text?.isEmpty == false }
  }

  /// what it asks while it waits for the person: a card to allow, or a question of its own
  private(set) var asks: WireMenu?
  /// the first look at it is over
  private(set) var isRead = false
  /// steps that are unfolded, and what is unfolded in them (Steplines.swift)
  var unfolded: Set<String> = []
  private(set) var trouble: String?
  /// where the card is scrolled to, and how many of its messages are there by now: further up more of them come
  let scroller = ChatScroller()
  private(set) var shown = Watch.some
  private static let some = 24
  /// what came while the card was not open, and the newest of it for a moment
  private(set) var news = 0
  private(set) var word: String?
  /// what was read last, and of whom: it is asked for again only when it has changed
  @ObservationIgnored private var mark: (of: String, etag: String?) = ("", nil)
  /// a conversation begun anew in the same pane is still the one that is looked at
  private static func seat(_ s: Session) -> String { "\(s.place) \(s.pane)" }

  /// where the one stands that is looked at
  var seat: String { session.map(Self.seat) ?? "" }
  func look(_ s: Session, opens: Bool = true) {
    if session.map(Self.seat) != Self.seat(s) {
      if let old = session { (Self.drafts[Self.seat(old)], Self.keptBags[Self.seat(old)]) = (draft, bags) }
      bags = Self.keptBags.removeValue(forKey: Self.seat(s)) ?? []
      (draft, problem, answering) = (Self.drafts[Self.seat(s)] ?? "", nil, nil)
      (talk, asks, isRead, trouble, mark, shown) = ([], nil, false, nil, ("", nil), Self.some)
    }
    session = s
    guard opens else { return }
    if stand != .open || talk.isEmpty { scroller.waitsAbove(false); scroller.jump(animated: false) }
    stand = .open
    // (the cursor goes there by itself only where that brings up no keyboard)
    focus.take()
  }
  func close() { if let old = session { (Self.drafts[Self.seat(old)], Self.keptBags[Self.seat(old)]) = (draft, bags) }; (draft, problem, bags) = ("", nil, []); toChat(); focus.drop(); (session, talk, asks, isRead, trouble, news, word, mark) = (nil, [], nil, false, nil, 0, nil, ("", nil)) }
  /// what the board says of it by now. It stays as it was last seen when it is there no more
  func meets(_ all: [Session]) { if let s = session, let now = all.first(where: { $0.id == s.id }) ?? all.first(where: { Self.seat($0) == Self.seat(s) }), now != s { session = now } }

  /// reads it again and again, for as long as somebody looks: often while it works, seldom while only its face is there
  func follow(_ reach: any Reaching, isSeen: @escaping () -> Bool) async {
    while !Task.isCancelled {
      if let s = session, isSeen() {
        do {
          try await read(s, reach)
          let asks = Mood(s) == .needs ? try? await reach.menu(s.id) : nil
          if session?.id == s.id { stands(asks); (isRead, trouble) = (true, nil) }
        } catch {
          if Task.isCancelled { return }
          if session?.id == s.id { (isRead, trouble) = (true, (error as? PurrError)?.message ?? error.localizedDescription) }
        }
      }
      if stand == .open, isSeen(), let s = session { reach.sees(s.id) }
      // (whoever has begun or stopped is read at once, and words that come in are read as they come)
      let was = session?.status, until = Date.now + Thrift.shared.wait(stand != .open ? 8 : session.map(Mood.init) == .works ? 2 : 4)
      repeat { try? await Task.sleep(for: .milliseconds(200)) } while !Task.isCancelled && Date.now < until && session?.status == was && !(stand == .open && session.map { reach.isWriting($0.id) } == true)
    }
  }
  private func read(_ s: Session, _ reach: any Reaching) async throws {
    if mark.of != s.id { mark = (s.id, nil) }
    guard let r = try await reach.transcript(s.id, etag: mark.etag), session?.id == s.id else { return }
    let all = await Self.messages(r.messages)
    guard session?.id == s.id else { return }
    mark.etag = r.etag
    if isRead, stand != .open, let now = Self.last(all), now != Self.last(talk) { news += 1; word = Transcript.oneLine(Transcript.plain(now), 90) }
    talk = all
    // words that went out from here are in the transcript by now
    mine.removeAll { m in
      guard m.seat == Self.seat(s) || m.session == s.session, let there = all.first(where: { $0.author == .me && !m.known.contains($0.id) && Self.same($0.text, m.message.text) && $0.files.isEmpty == m.message.files.isEmpty }) else { return false }
      if !m.message.files.isEmpty { sentFiles[there.id] = m.message.files }
      return true
    }
  }
  /// (hours of work are thousands of lines: they are put together beside the window, not in it)
  static func messages(_ wire: [WireMessage]) async -> [Message] {
    await Task.detached {
      var all = Transcript.messages(wire)
      // what was done on the way is kept of the last answers alone (Steplines.swift): hours of the rest need not lie about
      for i in all.indices.dropLast(30) { if all[i].text.isEmpty { all[i].steps.removeAll { $0.kind != .say } } else { all[i].steps = [] } }
      return all
    }.value
  }

  /// What an oracle said in one turn: its answer, and until there is one the words it wrote between its steps
  static func words(_ m: Message) -> String { m.text.isEmpty ? m.steps.filter { $0.kind == .say }.compactMap(\.text).joined(separator: "\n\n") : m.text }
  private static func last(_ all: [Message]) -> String? {
    guard let m = all.last(where: { $0.author == .oracle && !words($0).isEmpty }) else { return nil }
    return m.text.isEmpty ? m.steps.last { $0.kind == .say && $0.text?.isEmpty == false }?.text : m.text
  }

  /// what can be read of it, without what it only did
  var lines: [Message] {
    let seat = session.map(Self.seat)
    return talk.filter(Self.isRead) + mine.filter { $0.seat == seat || $0.session == session?.session }.map(\.message)
  }

  // ── pictures and files for the next message ──
  /// One that waits in the field. It is on its way from the moment it is picked, and the message waits for it
  @MainActor @Observable final class Bag: Identifiable {
    let id = UUID().uuidString
    private(set) var name: String
    private(set) var local: URL?
    private(set) var isUp = false
    /// why it did not get there
    private(set) var trouble: String?
    @ObservationIgnored private let go: (Bag) async throws -> String
    @ObservationIgnored private var way: Task<String, Error>?
    init(_ name: String, _ local: URL?, _ reach: any Reaching, _ fetch: @escaping @Sendable () async -> URL?) {
      (self.name, self.local) = (name, local)
      go = { bag in
        if bag.local == nil || !bag.isHere {
          guard let u = await fetch() else { throw PurrError.unreadable }
          // (made ready beside the screen's own work, for the field and for the chat)
          for side in [Bag.side, Shots.large.width] { await Pictures.prepare(u, max: side) }
          (bag.local, bag.name, bag.isHere) = (u, u.lastPathComponent, true)
        }
        return try await reach.upload(bag.local!, name: bag.name, mediaType: Transcript.mediaType(bag.name)).path
      }
      start()
    }
    static let side: CGFloat = 64
    private var isHere = false
    var file: Attachment { Attachment(id: id, name: name, path: "", mediaType: Transcript.mediaType(name), local: local) }
    func start() {
      trouble = nil
      way = Task {
        do { let path = try await go(self); isUp = true; return path } catch { trouble = Say.problem((error as? PurrError)?.message ?? error.localizedDescription); throw error }
      }
    }
    /// what the message calls it. One that did not get there is tried once more
    func arrives() async throws -> String { if trouble != nil || way == nil { start() }; return try await way!.value }
  }
  private(set) var bags: [Bag] = []
  /// those that wait in the fields of others, by where they are
  private static var keptBags: [String: [Bag]] = [:]
  func attach(_ urls: [URL], _ reach: any Reaching) { for u in urls { attach(u.lastPathComponent, u, reach) { u } } }
  func attach(_ name: String, _ local: URL?, _ reach: any Reaching, _ fetch: @escaping @Sendable () async -> URL?) {
    guard session != nil else { return }
    // (an answer takes words alone)
    guard asks == nil else { problem = Say.problem(PurrError.asks); return }
    guard bags.count < 10 else { problem = Say.problem(PurrError.tooMany.message); return }
    problem = nil
    bags.append(Bag(name, local, reach, fetch))
  }
  func drop(_ b: Bag) { bags.removeAll { $0.id == b.id } }
  /// what was sent from here is shown as it was picked: out of the transcript it would have to be fetched again
  private var sentFiles: [String: [Attachment]] = [:]
  func files(of m: Message) -> [Attachment] { sentFiles[m.id].flatMap { $0.count == m.files.count ? $0 : nil } ?? m.files }

  // ── writing back ──
  let focus = ComposerFocus()
  /// what one is writing to them. Everybody has a draft of their own for as long as the app is open
  var draft = ""
  private static var drafts: [String: String] = [:]
  /// words that went out and do not stand in the transcript yet. known: messages of the same words that stood there before
  /// session: one that was asleep has another pane when it has heard them
  private struct Mine { let seat: String, session: String; var message: Message; let known: Set<String> }
  private var mine: [Mine] = []
  /// words, pictures or an answer are still on their way
  var isSending: Bool { answering != nil || mine.contains { $0.message.delivery == .sending } }
  /// why the last words, or the last answer, did not get there
  private(set) var problem: String?
  func tells(_ p: String) { problem = p }
  /// the answer that is on its way
  private(set) var answering: Int?
  /// since when the question stands there, and the one that was answered just now: it may still be told of for a moment
  @ObservationIgnored private var asked = Date.distantPast
  @ObservationIgnored private var done: (question: WireMenu, at: Date)?
  private static func same(_ a: String, _ b: String) -> Bool { a.filter { !$0.isWhitespace } == b.filter { !$0.isWhitespace } }

  private func stands(_ now: WireMenu?) {
    if let d = done, d.at.timeIntervalSinceNow > -4, d.question.asks(now) { return }
    if let now, now.asks(asks) { return }
    if now == nil, asks == nil { return }
    (asks, asked) = (now, .now)
  }
  /// Also while it works: then they wait, and go out when it is through. While it asks something the words are the answer, if the question takes some
  /// words that do not come from its field. What stands there stays, unless these did not get through: then they stand there, too
  func says(_ words: String, _ reach: any Reaching) {
    guard asks == nil else { return }
    let kept = (draft, bags)
    (draft, bags) = (words, [])
    send(reach)
    (draft, bags) = kept
  }
  func send(_ reach: any Reaching) {
    let text = draft.trimmingCharacters(in: .whitespacesAndNewlines), with = bags
    guard !text.isEmpty || !with.isEmpty, let s = session else { return }
    if let q = asks {
      guard !text.isEmpty, let own = q.options.first(where: { $0.text == true }) else { problem = Say.problem(PurrError.asks); return }
      return answer(own.n, text, reach)
    }
    (draft, problem, bags) = ("", nil, [])
    let seat = Self.seat(s)
    var m = Message(id: "mine-\(UUID().uuidString)", author: .me, text: text, at: .now)
    m.delivery = .sending
    m.files = with.map(\.file)
    mine.append(Mine(seat: seat, session: s.session, message: m, known: Set(talk.filter { $0.author == .me && Self.same($0.text, text) }.map(\.id))))
    scroller.jump()
    Task {
      do {
        var paths: [String] = []
        for b in with { paths.append(try await b.arrives()) }
        // (a photo may have come out of iCloud only now)
        if !with.isEmpty, let i = mine.firstIndex(where: { $0.message.id == m.id }) { mine[i].message.files = with.map(\.file) }
        try await reach.type(text, files: paths, into: s.id)
        Boot.shared.store.files.wrote(to: s)
        if let i = mine.firstIndex(where: { $0.message.id == m.id }) { mine[i].message.delivery = .sent }
        await again(s, reach)
        // (what is not in the chat by then will not come)
        try? await Task.sleep(for: .seconds(60))
        mine.removeAll { $0.message.id == m.id }
      } catch {
        mine.removeAll { $0.message.id == m.id }
        // nothing is lost: words and pictures stand in the field again
        if session.map(Self.seat) == seat || session?.session == s.session {
          draft = draft.isEmpty || text.isEmpty ? text + draft : text + "\n" + draft
          bags = with + bags
          problem = Say.problem((error as? PurrError)?.message ?? error.localizedDescription)
        } else { (Self.drafts[seat], Self.keptBags[seat]) = (text, with + (Self.keptBags[seat] ?? [])) }
      }
    }
  }
  /// it shall stop what it does
  func stops(_ reach: any Reaching) {
    guard let s = session else { return }
    Task { do { try await reach.interrupt(s.id) } catch { problem = Say.problem((error as? PurrError)?.message ?? error.localizedDescription) } }
  }
  func answer(_ n: Int, _ text: String? = nil, _ reach: any Reaching) { reply(n, reach, ownWords: text != nil) { try await reach.choose($0.id, option: n, text: text, cancel: false) } }
  private func reply(_ n: Int, _ reach: any Reaching, ownWords: Bool, _ go: @escaping (Session) async throws -> Void) {
    // nobody can have read a question that came just now: that click was meant for something else
    guard answering == nil, asked.timeIntervalSinceNow < -0.6, let s = session, let q = asks else { return }
    (answering, problem) = (n, nil)
    Task {
      do {
        // (another card may stand there by now)
        guard q.asks(try await reach.menu(s.id)) else { throw PurrError.another }
        try await go(s)
        Boot.shared.store.files.wrote(to: s)
        done = (q, .now)
        if session?.id == s.id { asks = nil; if ownWords { draft = "" }; scroller.jump() }
        await again(s, reach)
      } catch { if session?.id == s.id { problem = Say.problem(error.localizedDescription) } }
      answering = nil
    }
  }
  private func again(_ s: Session, _ reach: any Reaching) async {
    try? await Task.sleep(for: .milliseconds(700))
    if session?.id == s.id { try? await read(s, reach) }
  }
  /// the end of a long transcript was read, not all of it
  static func isCut(_ m: Message) -> Bool { m.author == .note && (m.text == "cut" || m.text == "gap") }
  var hasOlder: Bool {
    let l = lines; return l.count > shown || l.prefix(2).contains(where: Self.isCut)
  }
  /// somebody scrolled up to the first message that is there
  func older(_ reach: any Reaching) {
    if lines.count > shown { shown += Self.some; return }
    guard let s = session, reach.readsMore(s.id) else { scroller.waitsAbove(false); return }
    shown += Self.some
    Task { try? await read(s, reach); try? await Task.sleep(for: .seconds(0.3)); scroller.waitsAbove(false) }
  }
  func hush() { word = nil }
  /// what it does at this moment: the last thing it began
  static func doing(_ all: [Message]) -> String {
    guard let last = all.last, last.author == .oracle, let step = last.steps.last(where: { $0.kind == .tool }) else { return L("กำลังทำ", "At work") }
    return [Say.tool(step.tool).now, step.detail ?? ""].filter { !$0.isEmpty }.joined(separator: " ")
  }
  /// the picture that it looks at at this moment: the last thing it began, and nothing else has begun since
  static func looksAt(_ all: [Message]) -> Step? {
    guard let last = all.last, last.author == .oracle, let step = last.steps.last(where: { $0.kind == .tool }), step.tool == "Read", step.state == .running || step.state == .ok else { return nil }
    return step.pictures.isEmpty && !Transcript.mediaType(step.detail ?? "").hasPrefix("image/") ? nil : step
  }
}

extension Hand {
  static let card = CGSize(width: 440, height: 690), corner: CGFloat = 20, art: CGFloat = 226, bubble: CGFloat = 76, bar: CGFloat = 400, barArt: CGFloat = 280, inset: CGFloat = 10
}

/// Whoever is looked at, as a card, and a second one at the other side (Two.swift). As faces they stand at the sides: Sides.swift
struct Corner: View {
  let desk: Desk
  var body: some View {
    GeometryReader { g in
      let ground = desk.ground(g.size.width), isBar = !ground.isOver
      ZStack {
        Color.clear.allowsHitTesting(false)
        // (the page is gone, and with it what one takes the window by)
        if ground.isFull { Color.clear.frame(height: Self.head).dragsWindow().frame(maxHeight: .infinity, alignment: .top) }
        // (a card on its way to the other side: there it will stand)
        if let c = desk.crossing { place(Landing(to: c.to, isOver: c.isOver), c.to, ground, g.size).allowsHitTesting(false).accessibilityHidden(true) }
        TearShade(desk: desk)
        ForEach(desk.cards, id: \.slot) { w in
          if let s = w.session {
            place(WatchCard(desk: desk, w: w, s: s, isBar: isBar, art: min(isBar ? Hand.barArt : Hand.art, max(132, g.size.height * (isBar ? 0.23 : 0.24))), wide: wide(ground, g.size)), w.edge, ground, g.size, w).zIndex(desk.tear?.w === w ? 1 : 0)
          }
        }
        // one message to many is written where one person is read otherwise
        if let h = desk.horn { place(HornCard(desk: desk, h: h, isBar: isBar), desk.hornEdge, ground, g.size).id(ObjectIdentifier(h)) }
        if desk.hasBoth {
          let x = 2 * Hand.inset + BothBox.tall
          BothBox(desk: desk).frame(width: ground.isFull ? g.size.width - 2 * Hand.inset : 2 * Hand.bar + Hand.inset).padding(.horizontal, Hand.inset).padding(.bottom, Hand.inset).frame(minHeight: x, alignment: .bottom)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: desk.joined == .right && !ground.isFull ? .bottomTrailing : .bottomLeading).transition(.move(edge: .bottom).combined(with: .opacity))
        }
        TwoKeys(desk: desk)
      }
      .moves(.spring(duration: 0.34, bounce: 0.12), "\(ground) \(desk.filled == nil) \(desk.cards.map { "\($0.slot) \($0.edge)" }) \(desk.horn == nil) \(desk.hornEdge)")
      .onChange(of: g.size.width, initial: true) { desk.width = g.size.width }
    }
    .background { ForEach(desk.opened) { Reads(desk: desk, w: $0) } }
  }
  private func wide(_ ground: Ground, _ all: CGSize) -> CGFloat { desk.wide(ground, all.width, alone: desk.laidFull != nil) }
  private static func side(_ all: CGSize) -> CGFloat { all.width < 600 ? 12 : Hand.corner }
  /// Beside the page, as high as the window; two without a page between them have half of it each. Or over the page, where the window is too small for both
  private func place(_ card: some View, _ edge: Watch.Side, _ ground: Ground, _ all: CGSize, _ w: Watch? = nil) -> some View {
    let inner = desk.inner(edge, ground), left = (inner ?? edge) == .left, isBar = !ground.isOver, side = Self.side(all), full = Self.top(true)
    let here = Stand(wide: wide(ground, all), tall: isBar ? nil : min(Hand.card.height, all.height - 2 * side - 40), top: isBar ? Self.top(left || desk.areTwo && ground.left > 0 || ground.isFull) : side, foot: isBar ? Hand.inset + (desk.hasBoth ? BothBox.tall + Hand.inset : 0) : side, side: isBar ? Hand.inset : side, inner: inner == nil ? 0 : Hand.bar + Hand.inset)
    return card.modifier(Stands(desk: desk, w: w, left: left, here: here, full: Stand(wide: all.width - 2 * Hand.inset, tall: all.height - full - Hand.inset, top: full, foot: Hand.inset, side: Hand.inset, inner: 0)))
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: left ? .bottomLeading : .bottomTrailing)
      .transition(isBar ? .move(edge: left ? .leading : .trailing).combined(with: .opacity) : .scale(scale: 0.12, anchor: left ? .bottomLeading : .bottomTrailing).combined(with: .opacity))
  }
  /// (on a Mac the window's own buttons are at the left. The heads of two stand at one height)
  private static func top(_ isLow: Bool) -> CGFloat {
    0
  }
  private static let head: CGFloat = 46
}

/// the place at the other side, as large as the card that comes: it lights up as soon as letting go would leave it there
private struct Landing: View {
  let to: Watch.Side, isOver: Bool
  var body: some View {
    let shape = RoundedRectangle(cornerRadius: 34, style: .continuous)
    shape.fill(T.accent.opacity(isOver ? 0.2 : 0.07)).overlay(shape.strokeBorder(isOver ? T.accent : T.ink(0.28), style: StrokeStyle(lineWidth: isOver ? 2.5 : 1.5, dash: isOver ? [] : [7, 6])))
      // (near the edge, where the card comes last)
      .overlay(alignment: to == .left ? .leading : .trailing) { VStack(spacing: 9) { Image(systemName: to == .left ? "arrow.left.to.line" : "arrow.right.to.line").font(.system(size: 24, weight: .semibold)); Text(L("ย้ายมา\nฝั่งนี้", "Move it\nhere")).font(.system(size: 15, weight: .semibold)).multilineTextAlignment(.center) }.foregroundStyle(isOver ? T.accentText : T.text2).frame(width: 96).padding(.vertical, 16).background(T.page.opacity(0.9), in: .rect(cornerRadius: 20, style: .continuous)).padding(18) }
      .animation(.easeOut(duration: 0.14), value: isOver).transition(.opacity).sensoryFeedback(.selection, trigger: isOver)
  }
}

/// Reads one of them for as long as it is open
private struct Reads: View {
  let desk: Desk, w: Watch
  var body: some View {
    Color.clear.frame(width: 0, height: 0)
      // (opened again it is read at once, not when the slow round of its face is over)
      .task(id: "\(w.session?.pane ?? "") \(w.session?.place ?? "")") { await w.follow(desk.reach) { desk.isSeen } }
  }
}

extension View {
  /// It goes with the finger that draws it to its edge of the window, from wherever on it. Let go past a third of the way, or with a push, it is gone; else it
  /// comes back. Drawn the other way it goes across the window: past the middle, or with a push, it stands at the other side from then on
  /// wide: how wide it is. nil: there is no other side for it
  /// now: at which side it stands at this moment
  func drawnAway(_ side: Watch.Side, now: @escaping () -> Watch.Side, _ desk: Desk, turns: Turns? = nil, wide: CGFloat? = nil, crosses: @escaping () -> Void = {}, card: Session? = nil, close: @escaping (CGPoint) -> Void = { _ in }, _ gone: @escaping () -> Void) -> some View { modifier(DrawnAway(side: side, now: now, desk: desk, turns: turns, wide: wide, crosses: crosses, gone: gone, card: card, close: close)) }
}
/// a card on its way to the other side, and whether it would stay there if it were let go now
struct Crossing: Equatable { let to: Watch.Side, isOver: Bool }

private struct DrawnAway: ViewModifier {
  let side: Watch.Side, now: () -> Watch.Side, desk: Desk, turns: Turns?, wide: CGFloat?, crosses: () -> Void, gone: () -> Void, card: Session?, close: (CGPoint) -> Void
  @State private var drawn: CGFloat = 0
  /// (a gesture may still hold this view as it was before the card changed sides, and what goes across would be taken for out: so it never uses `side`)
  private func out(_ d: CGSize) -> CGFloat { now() == .left ? -d.width : d.width }
  /// so far it is to the other side
  private var across: CGFloat? { wide.map { desk.width - $0 - 2 * Hand.inset }.flatMap { $0 > 80 ? $0 : nil } }
  private func moves(_ far: CGFloat) {
    let way = across
    drawn = way == nil ? max(0, far) : max(-(way ?? 0), far)
    let to = way.flatMap { far < -28 ? Crossing(to: now().across, isOver: -far > $0 * 0.5) : nil }
    if desk.crossing != to { desk.crossing = to }
  }
  /// push: how fast it went when it was let go, points a second
  private func ends(_ far: CGFloat, _ push: CGFloat) {
    if desk.crossing != nil { desk.crossing = nil }
    if far > 120 || (far > 30 && far + push * 0.18 > 220) { return gone() }
    // (from where the finger left it, in one stroke to its new place: the same spring as that of the cards)
    if let way = across, -far > way * 0.5 || (far < -40 && -(far + push * 0.2) > way * 0.75) { return withAnimation(Motion.isLess ? nil : .spring(duration: 0.34, bounce: 0.12)) { drawn = 0; crosses() } }
    withAnimation(Motion.isLess ? nil : .spring(duration: 0.3, bounce: 0.12)) { drawn = 0 }
  }
  @State private var fallen = CGPoint.zero
  /// By its head it comes along downwards. A little further, and it is a face under the finger, which stays at the nearer edge when it is let go. (Closed it is from there, over the cross)
  private func falls(_ state: UIGestureRecognizer.State, _ far: CGPoint, _ at: CGPoint, _ push: CGFloat) {
    let isFace = far.y > 110
    switch state {
    case .began, .changed: fallen = CGPoint(x: far.x, y: max(0, far.y)); desk.falling = isFace ? card.map { ($0, at) } : nil
    case .ended where isFace || far.y > 40 && push > 700: desk.falling = nil; close(at); fallen = .zero
    default: desk.falling = nil; withAnimation(Motion.isLess ? nil : .spring(duration: 0.32, bounce: 0.14)) { fallen = .zero }
    }
  }
  func body(content: Content) -> some View {
    content.background { Finger(now: now, turns: turns, crosses: across != nil, moves: moves, ends: ends, falls: falls) }.offset(x: side == .left ? -drawn : drawn)
      .scaleEffect(1 - min(0.55, fallen.y / 1300), anchor: .top).offset(x: fallen.x, y: fallen.y).opacity(fallen.y > 110 ? 0 : 1)
  }
}

/// A finger anywhere on the card, on a row, a button or a text, too. Those have it from the moment it comes down and never give it up to a gesture of SwiftUI, so
/// this one is UIKit's and listens at the window. Once the finger goes to the edge, whatever it had begun there is broken off: nothing is pressed when it is lifted
private struct Finger: UIViewRepresentable {
  let now: () -> Watch.Side, turns: Turns?, crosses: Bool, moves: (CGFloat) -> Void, ends: (CGFloat, CGFloat) -> Void, falls: (UIGestureRecognizer.State, _ far: CGPoint, _ at: CGPoint, _ push: CGFloat) -> Void
  func makeUIView(context: Context) -> Under { Under() }
  func updateUIView(_ v: Under, context: Context) { (v.now, v.turns, v.crosses, v.moves, v.ends, v.falls) = (now, turns, crosses, moves, ends, falls) }
  final class Under: UIView, UIGestureRecognizerDelegate {
    /// it goes from tab to tab, and the card stays
    private var isTurn = false
    /// taken by its head and drawn down: to the bin
    private var isFall = false
    var falls: (UIGestureRecognizer.State, _ far: CGPoint, _ at: CGPoint, _ push: CGFloat) -> Void = { _, _, _, _ in }
    var turns: Turns?
    var now: () -> Watch.Side = { .right }, crosses = false, moves: (CGFloat) -> Void = { _ in }, ends: (CGFloat, CGFloat) -> Void = { _, _ in }
    private lazy var pan: UIPanGestureRecognizer = { let p = UIPanGestureRecognizer(target: self, action: #selector(goes)); p.delegate = self; p.maximumNumberOfTouches = 1; return p }()
    override func willMove(toWindow new: UIWindow?) { super.willMove(toWindow: new); pan.view?.removeGestureRecognizer(pan); new?.addGestureRecognizer(pan) }
    private func out(_ p: CGPoint) -> CGFloat { now() == .left ? -p.x : p.x }
    /// what lies under the finger, from the smallest to the window
    private var below: [UIView] { window.map { w in Array(sequence(first: w.hitTest(pan.location(in: w), with: nil) ?? w) { $0.superview }) } ?? [] }
    func gestureRecognizer(_ g: UIGestureRecognizer, shouldReceive t: UITouch) -> Bool { bounds.contains(t.location(in: self)) }
    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }
    override func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
      guard g === pan else { return super.gestureRecognizerShouldBegin(g) }
      let v = pan.velocity(in: window)
      isFall = turns.map { t in pan.location(in: self).y - pan.translation(in: self).y <= t.head && v.y > 0 && v.y > abs(v.x) * 1.3 } ?? false
      if isFall { isTurn = false; return true }
      isTurn = turns.map { t in pan.location(in: self).y > t.head && t.has(v.x < 0 ? 1 : -1) } ?? false
      guard isTurn || out(v) > 0 || crosses, abs(v.x) > abs(v.y) * 1.4 else { return false }
      // (from the very edge of the card it always goes to the tab beside it, whatever lies there)
      let x = pan.location(in: self).x - pan.translation(in: self).x
      if isTurn, x < 36 || x > bounds.width - 36 { return true }
      // a canvas has no end: a finger moves it only as long as something of it is out of sight on that side
      if let b = below.lazy.compactMap({ $0 as? BoardView }).first { return !b.hides(v.x > 0) }
      // code that is wider than the card goes to its own end first
      return !below.contains { x in (x as? UIScrollView).map { s in let rest = s.contentSize.width - s.bounds.width; return rest > 1 && (v.x > 0 ? s.contentOffset.x > 1 : s.contentOffset.x < rest - 1) } ?? false }
    }
    @objc private func goes() {
      let far = out(pan.translation(in: window))
      if isFall {
        if pan.state == .began { for g in below.flatMap({ $0.gestureRecognizers ?? [] }) where g !== pan && g.isEnabled { g.isEnabled = false; g.isEnabled = true } }
        return falls(pan.state, pan.translation(in: window), pan.location(in: window), pan.velocity(in: window).y)
      }
      if isTurn, let t = turns {
        let x = pan.translation(in: window).x
        switch pan.state {
        case .began: for g in below.flatMap({ $0.gestureRecognizers ?? [] }) where g !== pan && g.isEnabled { g.isEnabled = false; g.isEnabled = true }; t.moves(x)
        case .changed: t.moves(x)
        case .ended: t.ends(x, pan.velocity(in: window).x, max(200, bounds.width))
        default: t.ends(0, 0, max(200, bounds.width))
        }
        return
      }
      switch pan.state {
      case .began: for g in below.flatMap({ $0.gestureRecognizers ?? [] }) where g !== pan && g.isEnabled { g.isEnabled = false; g.isEnabled = true }; moves(far)
      case .changed: moves(far)
      case .ended: ends(far, out(pan.velocity(in: window)))
      default: ends(0, 0)
      }
    }
  }
}

/// how a finger under the head goes from tab to tab. head: so far down the card itself is taken; has: is there one at that side; moves, ends: points to the right, and how fast
struct Turns { let head: CGFloat, has: (Int) -> Bool, moves: (CGFloat) -> Void, ends: (_ far: CGFloat, _ push: CGFloat, _ wide: CGFloat) -> Void }
/// (a view of its own: only this one follows the finger)
private struct Slides: ViewModifier {
  let w: Watch
  func body(content: Content) -> some View { content.offset(x: w.slide).opacity(1 - min(0.5, abs(w.slide) / 700)).clipped() }
}

/// a picture as large as the card, or the letters on their colour
private struct Art: View {
  let face: Face, height: CGFloat
  var body: some View {
    let c = RGB(face.color)
    ZStack {
      if let url = face.image, let img = Pictures.image(url, max: 460) {
        // a face looks out of the upper half of its picture: so much more is taken from the foot than from the top
        GeometryReader { g in
          let all = g.size.width * img.size.height / max(1, img.size.width)
          Image(platform: img).resizable().interpolation(.high).frame(width: g.size.width, height: max(all, g.size.height)).offset(y: -max(0, all - g.size.height) * 0.3)
        }
      }
      else { LinearGradient(colors: [c.color, c.mixed(.black, 0.45).color], startPoint: .topLeading, endPoint: .bottomTrailing); Text(face.emoji).font(.system(size: height * 0.62, weight: .bold)).foregroundStyle(.white.opacity(0.2)).fixedSize() }
    }
    .frame(maxWidth: .infinity).frame(height: height).clipped()
    .overlay(LinearGradient(stops: [.init(color: .black.opacity(0.32), location: 0), .init(color: .clear, location: 0.34), .init(color: T.float.opacity(0.62), location: 0.68), .init(color: T.float, location: 1)], startPoint: .top, endPoint: .bottom))
    .accessibilityHidden(true)
  }
}

private struct WatchCard: View {
  let desk: Desk, w: Watch, s: Session, isBar: Bool, art: CGFloat, wide: CGFloat
  @State private var dropping = false
  /// as wide as one reads well
  private var column: CGFloat? { isFilled ? Hand.talk : nil }
  /// it is in two hands: its words keep their width until it snaps
  private var torn: Tear? { desk.tear.flatMap { $0.w === w ? $0 : nil } }
  private var isFilled: Bool { desk.filled === w }
  var body: some View {
    let all = desk.spots(of: s), name = desk.names[s.id] ?? s.soul, two = desk.areTwo, mood = Mood(s)
    return VStack(spacing: 0) {
      Art(face: desk.face(s), height: art).overlay(alignment: .top) {
        HStack(spacing: 8) {
          HStack(spacing: 7) { if mood == .works { SpinArc(mood.ink, width: 2, part: 0.7).frame(width: 13, height: 13) } else { Circle().fill(mood == .free ? Color.white.opacity(0.5) : mood.ink).frame(width: 9, height: 9) }; Txt(mood.words, .small.weight(.semibold), .white).lineLimit(1) }
            .padding(.horizontal, 12).frame(height: Hand.level + 4).background(.black.opacity(0.5), in: .capsule)
          Spacer(minLength: 0)
          if s.host != Place.rooms { round("square.and.pencil", L("แชตใหม่กับ \(name)", "New chat with \(name)")) { desk.begins(with: s) } }
          // (its pin, and the way to the other side, are in its menu: a right click or a hold on this head)
          // (the left one goes to the right one, or back; which of them it is does not change)
          if two, desk.joined == nil ? w.edge == .left : w.edge != desk.joined, desk.hasPage(desk.width) {
            round(desk.joined == nil ? "rectangle.righthalf.inset.filled.arrow.right" : "arrow.left.and.right", desk.joined == nil ? L("ให้ยืนชิดกันทางขวา", "Put both at the right") : L("แยกไว้คนละข้าง", "One at each side")) { desk.joined = desk.joined == nil ? .right : nil }
          }
          round(isFilled ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right", isFilled ? L("ย่อกลับ", "Leave full screen") : two ? L("กาง \(name) เต็มจอ", "\(name) in full screen") : L("เต็มจอ", "Full screen")) { desk.fills(w) }
          round("minus", two ? L("ย่อ \(name) ไว้ที่ขอบ", "Make \(name) small") : L("ย่อไว้ที่ขอบ", "Make it small")) { desk.fold(w) }
          round("xmark", two ? L("ปิด \(name)", "Close \(name)") : L("ปิด", "Close")) { desk.shut(w) }
        }.padding(14)
      }
      // (here a card is taken: one finger draws it, two tear it open. On a canvas this is the only place for that)
      .overlay(alignment: .top) { Capsule().fill(.white.opacity(0.55)).frame(width: 40, height: 5).padding(.top, 5).allowsHitTesting(false).accessibilityHidden(true) }
      .overlay(alignment: .bottomLeading) {
        VStack(alignment: .leading, spacing: 2) {
          // (a long name leaves room for two signs only)
          ViewThatFits(in: .horizontal) { headed(name, false); headed(name, true) }
          HStack(spacing: 6) {
            Txt(s.isNew && !s.about.isEmpty ? s.about : s.isNew ? L("แชตใหม่", "New chat") : s.about, .row, T.text).lineLimit(1).padding(.trailing, 4)
            Image(systemName: desk.symbol(of: s)).font(.system(size: 12)).foregroundStyle(T.text2); Txt(desk.at(s), .body, T.text2).lineLimit(1).fixedSize()
            Spacer(minLength: 6)
          }
        }.padding(.horizontal, 20).padding(.bottom, 10)
      }.contentShape(Rectangle()).holds(desk, s, from: .card)
      if all.count > 1 { places(all) }
      Group {
        if w.isJobs, desk.isCat(s) { JobsOfOne(desk: desk, s: s).frame(maxWidth: column) } else { WatchTalk(desk: desk, w: w, s: s).frame(maxWidth: column).frame(width: torn?.talk).opacity(torn?.hides == true ? 0 : 1).frame(minWidth: 0, maxWidth: .infinity) }
      }.modifier(Slides(w: w))
      Rectangle().fill(T.line).frame(height: 1)
      Says(desk: desk, w: w, s: s, name: name).frame(maxWidth: column)
    }
    .takesFiles(over: $dropping) { w.attach($0, desk.reach); w.focus.take() }
    .overlay { if dropping { RoundedRectangle(cornerRadius: 34, style: .continuous).fill(T.float.opacity(0.92)).overlay { VStack(spacing: 8) { Image(systemName: "photo.badge.plus").font(.system(size: 28, weight: .medium)); Txt(L("วางเพื่อส่งให้ \(name)", "Drop to send to \(name)"), .row, T.text) }.foregroundStyle(T.text) }.allowsHitTesting(false) } }
    .background(T.float).clipShape(.rect(cornerRadius: 34, style: .continuous)).overlay { let has = two && w.focus.hasCursor; RoundedRectangle(cornerRadius: 34, style: .continuous).strokeBorder(T.ink(has ? 0.55 : 0.16), lineWidth: has ? 1.5 : 1).allowsHitTesting(false) }
    .background { RoundedRectangle(cornerRadius: 34, style: .continuous).fill(T.float).shadow(color: .black.opacity(isBar ? 0.18 : 0.45), radius: isBar ? 14 : 36, y: isBar ? 4 : 16) }
    .drawnAway(w.edge, now: { w.edge }, desk, turns: turns(all.count > 1), wide: isFilled ? nil : wide, crosses: { desk.joined = nil; desk.shift(w) }, card: s, close: { desk.circles(w, at: $0) }) { if isFilled { desk.fills(w) } else if desk.inner(w.edge, desk.ground(desk.width)) != nil { desk.joined = nil } else { desk.tuck(w) } }
    .tornOpen(desk, w, isAlone: !two || isFilled, head: nil, isOff: desk.menu.open != nil || desk.seek != nil)
    .background { if desk.seek == nil, desk.active === w { Button("") { if !desk.menuKey(.escape) { if isFilled { desk.fills(w) } else { desk.fold(w) } } }.keyboardShortcut(.cancelAction).opacity(0).accessibilityHidden(true) } }
    .accessibilityElement(children: .contain).accessibilityLabel(L("กำลังดู \(name)", "Looking at \(name)"))
  }
  private enum Tab { case chat, jobs }
  /// as they stand in the head, from the left to the right
  private var tabs: [Tab] { desk.isCat(s) ? [.chat, .jobs] : [.chat] }
  private var tab: Tab { w.isJobs && desk.isCat(s) ? .jobs : .chat }
  private func show(_ t: Tab) { w.isJobs = t == .jobs }
  /// Under the head a finger goes from tab to tab; behind the last one, and on the head, it takes the card
  private func turns(_ hasPlaces: Bool) -> Turns {
    func beside(_ by: Int) -> Tab? { let all = tabs; return all.firstIndex(of: tab).flatMap { all.indices.contains($0 + by) ? all[$0 + by] : nil } }
    return Turns(head: art + (hasPlaces ? 68 : 0), has: { beside($0) != nil }, moves: { w.turning += 1; w.slide = beside($0 < 0 ? 1 : -1) == nil ? $0 * 0.15 : $0 }, ends: { far, push, wide in
      let to = beside(far < 0 ? 1 : -1), goes = abs(far) > wide * 0.32 || abs(far) > 24 && far * push > 0 && abs(far + push * 0.18) > wide * 0.5
      guard let to, goes else { return withAnimation(Motion.isLess ? nil : .spring(duration: 0.26, bounce: 0.1)) { w.slide = 0 } }
      if Motion.isLess { w.slide = 0; return show(to) }
      let out = far < 0 ? -wide : wide
      withAnimation(.easeOut(duration: 0.11)) { w.slide = out }
      // (by the clock, and not by the end of the animation: that is not always told, and then nothing at all would stand there)
      w.turning += 1
      let turn = w.turning
      Task { @MainActor in
        try? await Task.sleep(for: .milliseconds(115))
        guard w.turning == turn else { return }
        var t = Transaction(); t.disablesAnimations = true
        withTransaction(t) { show(to); w.slide = -out * 0.6 }
        try? await Task.sleep(for: .milliseconds(16))
        withAnimation(.spring(duration: 0.24, bounce: 0.12)) { w.slide = 0 }
      }
    })
  }
  /// its name, and the switch between what was said and what it has to do
  private func headed(_ name: String, _ isTight: Bool) -> some View {
    HStack(spacing: 12) {
      Txt(name, .title, T.text).lineLimit(1)
      Spacer(minLength: 0)
      if desk.isCat(s) {
        let open = desk.jobs(of: desk.soul(s)).count { $0.state == .todo || $0.state == .doing }
        HStack(spacing: 0) {
          half("bubble.left.fill", L("แชต", "Chat"), isTight, !w.isJobs) { w.isJobs = false }
          half("checklist", L("งาน", "Tasks"), isTight, w.isJobs, n: open) { w.isJobs = true }
        }.padding(3).background(T.float.opacity(0.6), in: .capsule).background(T.ink(0.1), in: .capsule).overlay(Capsule().strokeBorder(T.ink(0.14), lineWidth: 1)).fixedSize()
      }
    }
  }
  private func half(_ symbol: String, _ words: String, _ isTight: Bool, _ on: Bool, n: Int = 0, _ then: @escaping () -> Void) -> some View {
    Button(action: then) {
      HStack(spacing: 6) { if isTight { Image(systemName: symbol).font(.system(size: 13, weight: .semibold)).foregroundStyle(on ? T.onText : T.text) } else { Txt(words, .small.weight(.semibold), on ? T.onText : T.text) }; if n > 0 { Txt("\(n)", .small.weight(.bold), on ? T.onText.opacity(0.7) : T.text2).monospacedDigit() } }
        .padding(.horizontal, isTight ? 10 : 12).frame(height: Hand.level).background(on ? T.text : .clear, in: .capsule).contentShape(Capsule())
    }.buttonStyle(.plain).hand().accessibilityLabel(words).accessibilityAddTraits(on ? .isSelected : [])
  }
  private func round(_ symbol: String, _ words: String, _ then: @escaping () -> Void) -> some View {
    Button(action: then) {
      Image(systemName: symbol).font(.system(size: 13, weight: .bold)).foregroundStyle(.white).frame(width: Hand.level + 4, height: Hand.level + 4).background(.black.opacity(0.5), in: .circle).contentShape(Circle())
    }.buttonStyle(.plain).hand().help(words).accessibilityLabel(words)
  }
  /// its other chats, the newest first: one of them is read at a time
  private func places(_ all: [Spot]) -> some View {
    ScrollViewReader { to in
      ScrollView(.horizontal) {
        HStack(spacing: 8) { ForEach(all) { tile($0).frame(maxWidth: 190).id($0.id) } }.padding(.horizontal, 14).thinScrollers()
      }.scrollIndicators(.hidden).padding(.vertical, 6).onAppear { to.scrollTo(s.id, anchor: .center) }.onChange(of: s.id) { withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.2)) { to.scrollTo(s.id, anchor: .center) } }
    }.fixedSize(horizontal: false, vertical: true)
  }
  private func tile(_ p: Spot) -> some View {
    let on = p.id == s.id, mood = Mood(p.session), at = desk.said(p.session)
    return Button { desk.read(p.session) } label: {
      VStack(alignment: .leading, spacing: 3) {
        Txt(p.what, .small.weight(.semibold), on ? T.onText : T.text).lineLimit(1)
        HStack(spacing: 5) { Circle().fill(mood.ink).frame(width: 8, height: 8); Txt([.needs, .works].contains(mood) || at == 0 ? mood.words : Desk.ago(at), .small, on ? T.onText.opacity(0.7) : T.text2).lineLimit(1) }
      }.padding(.horizontal, 11).frame(minWidth: 96, maxWidth: .infinity, minHeight: 56, alignment: .leading).background(on ? T.text : T.ink(0.08), in: .rect(cornerRadius: 16, style: .continuous)).contentShape(Rectangle())
    }.buttonStyle(.plain).hand().accessibilityLabel("\(p.what), \(p.about)").accessibilityAddTraits(on ? .isSelected : [])
  }
}

/// what was said, and what it does at this moment
private struct WatchTalk: View {
  let desk: Desk, w: Watch, s: Session
  var body: some View {
    let mood = Mood(s), all = w.lines.suffix(w.shown), older = w.hasOlder
    // the first one, and the first of every day, say the day too
    let days = Dictionary(zip(all.dropFirst(), all).map { ($0.id, !Calendar.current.isDate(at($0), inSameDayAs: at($1))) }, uniquingKeysWith: { a, _ in a })
    ChatScroll(w.scroller, hasOlder: older, short: .top, fills: false, loadOlder: { w.older(desk.reach) }) {
      VStack(alignment: .leading, spacing: 14) {
        if s.isNew, all.isEmpty { begins }
        else if !w.isRead { wait(L("กำลังอ่าน", "Reading")) }
        else if let t = w.trouble, all.isEmpty { Txt(Say.problem(t), .body, T.danger).fixedSize(horizontal: false, vertical: true) }
        else if older { wait(L("กำลังเปิดข้อความเก่า", "Loading what came before")) }
        else if !all.isEmpty { Txt(L("จุดเริ่มต้นของแชต", "The start of this chat"), .small, T.text3).frame(maxWidth: .infinity) }
        ForEach(all) { m in
          VStack(alignment: .leading, spacing: 5) {
            if m.author != .note, at(m) > .distantPast { when(m, days[m.id] ?? true) }
            row(m)
          }.message(m.id)
        }
        if let q = w.asks { Asking(desk: desk, w: w, s: s, q: q).id(q.card?.id) }
        else if mood == .needs { HStack(spacing: 9) { Image(systemName: "exclamationmark.circle.fill").font(.system(size: 15)).foregroundStyle(T.needsText); Txt(L("รอคำตอบจากคุณ", "Waits for your answer"), .body.weight(.semibold), T.needsText) } }
        else if mood == .works, w.isRead || !all.isEmpty {
          let looks = Thrift.shared.saves ? nil : Watch.looksAt(w.talk)
          wait(Watch.doing(w.talk))
          ZStack { if let looks { LiveShot(step: looks, chat: s.chat).id(looks.id).transition(.opacity) } }.frame(maxWidth: .infinity, alignment: .leading).moves(.easeOut(duration: 0.18), looks?.id)
        }
      }.scrollTargetLayout().padding(.horizontal, 20).padding(.vertical, 14).frame(maxWidth: .infinity, alignment: .leading)
    }.id(w.seat).frame(maxHeight: .infinity)
  }
  private func at(_ m: Message) -> Date { m.said ?? m.at ?? .distantPast }
  /// nobody has said anything yet: whom one talks to, and what for
  private var begins: some View {
    VStack(alignment: .leading, spacing: 6) {
      Txt(L("แชตใหม่กับ \(desk.names[s.id] ?? "")", "A new chat with \(desk.names[s.id] ?? "")"), .crew, T.text)
      if !s.about.isEmpty { Txt(s.about, .body, T.text2).fixedSize(horizontal: false, vertical: true) }
      Txt(L("พิมพ์ข้างล่าง หรือกดปุ่มคลื่นเสียงแล้วพูด", "Type below, or press the wave and talk"), .body, T.text3).fixedSize(horizontal: false, vertical: true).padding(.top, 6)
    }.padding(.top, 6)
  }
  private func when(_ m: Message, _ isNewDay: Bool) -> some View {
    Txt(isNewDay ? Say.day(at(m)) : Say.hour(at(m)), .small.weight(.semibold), T.text2).monospacedDigit().fixedSize().frame(maxWidth: .infinity, alignment: m.author != .oracle ? .trailing : .leading)
  }
  private func wait(_ words: String) -> some View { HStack(spacing: 10) { SpinArc(T.works, width: 2, part: 0.7).frame(width: 14, height: 14); Txt(words, .body, T.worksText).lineLimit(2).truncationMode(.middle) } }
  @ViewBuilder private func row(_ m: Message) -> some View {
    if m.author == .oracle {
      if let f = m.failure { Txt(Say.problem(f.detail), .body, T.danger).fixedSize(horizontal: false, vertical: true) } else {
        VStack(alignment: .leading, spacing: 10) {
          if m.steps.contains(where: { $0.kind == .tool }) { StepsFold(w: w, m: m, live: Mood(s) == .works && m.text.isEmpty && m.id == w.talk.last?.id, chat: s.chat) }
          if !Watch.words(m).isEmpty { MarkdownView(Watch.words(m), style: T.markdown).frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle()).passes(Watch.words(m), from: s, isMine: false, desk) }
        }
      }
    } else if m.author == .note {
      Txt(Say.note(m), .small, T.text2).lineLimit(1).frame(maxWidth: .infinity, minHeight: 30)
    } else {
      let c = RGB(desk.face(s).color), files = w.files(of: m), shots = files.filter { $0.isImage && ($0.local != nil || $0.path.hasPrefix("shot:") || m.id.hasPrefix("mine-")) }, rest = files.filter { f in !shots.contains { $0.id == f.id } }
      VStack(alignment: .trailing, spacing: 5) {
        if !shots.isEmpty { Shots(files: shots) }
        ForEach(rest) { f in HStack(spacing: 6) { Image(systemName: f.isImage ? "photo" : "paperclip").font(.system(size: 12, weight: .medium)); Txt(f.name, .small, T.text2).lineLimit(1).truncationMode(.middle) }.foregroundStyle(T.text2) }
        if !m.text.isEmpty { Txt(m.text, .chat, T.text).fixedSize(horizontal: false, vertical: true).lineLimit(8).padding(.horizontal, 15).padding(.vertical, 9).background(Color(light: RGB.white.mixed(c, 0.20), dark: RGB("#1B1B1D").mixed(c, 0.30)), in: .rect(cornerRadius: 20, style: .continuous)).opacity(m.delivery == .sending ? 0.55 : 1).passes(m.text, from: s, isMine: true, desk) }
        // (it takes nothing while it works: the words wait here, and go out by themselves)
        if m.delivery == .sending { Txt(Mood(s) == .works ? L("ส่งให้เองเมื่อทำเสร็จ", "Goes out when it is through") : L("กำลังส่ง", "Sending"), .small, T.text3) }
      }.frame(maxWidth: .infinity, alignment: .trailing).padding(.leading, 40)
    }
  }
}

/// A hold on what was said (a right click on the Mac): take it along, or give it to somebody else
private extension View {
  func passes(_ words: String, from s: Session, isMine: Bool, _ desk: Desk) -> some View {
    contextMenu {
      Button { Clip.copy(words) } label: { Label(L("คัดลอก", "Copy"), systemImage: "doc.on.doc") }
      Button { let who = desk.names[s.id] ?? s.soul; desk.passesOn(isMine ? words : L("ส่งต่อจาก \(who):", "Forwarded from \(who):") + "\n\n" + words) } label: { Label(L("ส่งต่อ…", "Forward…"), systemImage: "arrowshape.turn.up.right") }
    } preview: {
      // (an answer may be taller than the screen: its beginning says which one it is)
      Txt(String(words.prefix(420)), .chat, T.text).lineLimit(9).padding(16).frame(width: 340, alignment: .leading).background(T.float)
    }
  }
}

/// What it asks. A tool that wants to run says what it would do, to the last letter, before there is a yes; a question of its own has its answers
private struct Asking: View {
  let desk: Desk, w: Watch, s: Session, q: WireMenu
  /// all of it was unfolded
  @State private var isRead = false
  var body: some View {
    Group { if let c = q.card, case let a = Transcript.approval(c.id, c.tool, c.input, at: .now), q.question == [c.id] { tool(a, c) } else { question } }
      .padding(14).frame(maxWidth: .infinity, alignment: .leading).background(T.ink(0.04), in: .rect(cornerRadius: 20, style: .continuous)).overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(T.needs.opacity(0.45), lineWidth: 1))
  }
  private func tool(_ a: Ask, _ c: WireApproval) -> some View {
    let may = isRead || !Asked.isLong(a), name = desk.names[s.id] ?? s.soul
    return VStack(alignment: .leading, spacing: 12) {
      Txt(Say.askTitle(c.tool, name), .chat.weight(.semibold), T.needsText).fixedSize(horizontal: false, vertical: true)
      VStack(alignment: .leading, spacing: 8) {
        ForEach(a.parts) { p in
          let more = isRead ? 0 : Asked.hidden(p)
          VStack(alignment: .leading, spacing: 4) {
            if let t = Say.part(p.kind) { Txt(t, .small, T.text2) }
            Txt(Asked.text(p, in: c.cwd), .mono, T.text).lineLimit(more > 0 ? Asked.limit : nil).fixedSize(horizontal: false, vertical: true).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
            if more > 0 { Txt(L("ยังมีอีก \(more) บรรทัด", "\(more) more lines"), .small.weight(.semibold), T.needsText) }
          }.padding(.horizontal, 13).padding(.vertical, 10).background(ground(p.kind), in: .rect(cornerRadius: 13, style: .continuous)).accessibilityElement(children: .combine)
        }
      }
      HStack(spacing: 8) {
        if may { press(1, L("อนุญาต", "Allow"), .primary) } else { Button(L("อ่านทั้งหมดก่อน", "Read it all first")) { withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.2)) { isRead = true } }.buttonStyle(Pill(kind: .primary, height: 44)) }
        press(3, L("ไม่อนุญาต", "Do not allow"), .quiet)
        Spacer(minLength: 0)
      }
      if may { Button { w.answer(2, nil, desk.reach) } label: { HStack(spacing: 7) { if w.answering == 2 { SpinArc(T.needs, width: 2, part: 0.7).frame(width: 14, height: 14) }; Txt(Say.always(a), .small.weight(.semibold), T.text2) }.frame(minHeight: 34).contentShape(Rectangle()) }.buttonStyle(.plain).hand().disabled(w.answering != nil) }
    }
  }
  private func press(_ n: Int, _ words: String, _ kind: Pill.Kind) -> some View {
    Button { w.answer(n, nil, desk.reach) } label: { HStack(spacing: 8) { if w.answering == n { SpinArc(T.needs, width: 2, part: 0.7).frame(width: 15, height: 15) }; Text(words) } }.buttonStyle(Pill(kind: kind, height: 44)).disabled(w.answering != nil)
  }
  private func ground(_ k: AskPart.Kind) -> Color { switch k { case .before, .removed: T.danger.opacity(0.1); case .after, .content: T.done.opacity(0.13); default: T.well } }

  private var question: some View {
    VStack(alignment: .leading, spacing: 7) {
      Txt((q.question ?? []).joined(separator: "\n"), .chat.weight(.semibold), T.needsText).fixedSize(horizontal: false, vertical: true).padding(.bottom, 3)
      ForEach(q.options, id: \.n) { option($0) }
    }
  }
  private func option(_ o: WireAskOption) -> some View {
    Button { if o.text == true { w.focus.call() } else { w.answer(o.n, nil, desk.reach) } } label: {
      HStack(alignment: .firstTextBaseline, spacing: 10) {
        ZStack {
          if w.answering == o.n { SpinArc(T.needs, width: 2, part: 0.7).frame(width: 16, height: 16) }
          else if o.text == true { Image(systemName: "pencil").font(.system(size: 13, weight: .semibold)).foregroundStyle(T.text2) }
          else { Txt("\(o.n)", .small.weight(.semibold), T.text2) }
        }.frame(width: 24, height: 24).background(T.ink(0.09), in: .circle)
        VStack(alignment: .leading, spacing: 1) { Txt(o.label, .chat, T.text).fixedSize(horizontal: false, vertical: true); if let sub = o.sub, !sub.isEmpty { Txt(sub, .small, T.text2).fixedSize(horizontal: false, vertical: true) } }
        Spacer(minLength: 0)
      }.padding(.horizontal, 10).padding(.vertical, 9).frame(minHeight: 44).background(T.ink(0.05), in: .rect(cornerRadius: 13, style: .continuous)).contentShape(Rectangle())
    }.buttonStyle(.plain).hand().disabled(w.answering != nil)
  }
}

/// The pictures of a message, in boxes that are as large before they are here as after. None is fetched before it has been on the screen; a click shows it large
struct Shots: View {
  let files: [Attachment]
  static let large = CGSize(width: 220, height: 165)
  @State private var isSeen = false
  var body: some View {
    let n = files.count, one = n == 1 ? Self.large : n == 2 ? CGSize(width: 124, height: 110) : CGSize(width: 82, height: 82)
    VStack(alignment: .trailing, spacing: 6) {
      ForEach(Array(stride(from: 0, to: n, by: 3)), id: \.self) { i in
        HStack(spacing: 6) {
          ForEach(files[i..<min(i + 3, n)]) { f in
            if isSeen || f.local != nil { Picture(f, width: one.width, height: one.height, radius: 14) }
            else { RoundedRectangle(cornerRadius: 14, style: .continuous).fill(T.ink(0.06)).frame(width: one.width, height: one.height) }
          }
        }
      }
    }.onScrollVisibilityChange(threshold: 0.01) { if $0 { isSeen = true } }
  }
}

/// a picture or a file that goes with the next message: how far it is, and a way to take it out again
private struct BagView: View {
  let w: Watch, b: Watch.Bag
  var body: some View {
    let side = Watch.Bag.side, waits = !b.isUp && b.trouble == nil
    Group {
      if b.file.isImage { ZStack { RoundedRectangle(cornerRadius: 14, style: .continuous).fill(T.ink(0.08)); if b.local != nil { Picture(b.file, width: side, height: side, radius: 14).allowsHitTesting(false) } }.frame(width: side, height: side) } else {
        VStack(alignment: .leading, spacing: 4) { Image(systemName: "doc").font(.system(size: 15, weight: .medium)).foregroundStyle(T.text2); Txt(b.name, .small, T.text).lineLimit(2).truncationMode(.middle) }.padding(8).frame(width: 112, height: side, alignment: .topLeading).background(T.ink(0.08), in: .rect(cornerRadius: 14, style: .continuous))
      }
    }
    .overlay { if waits { RoundedRectangle(cornerRadius: 14, style: .continuous).fill(.black.opacity(0.35)); SpinArc(.white, width: 2.2).frame(width: 20, height: 20) } else if b.trouble != nil { RoundedRectangle(cornerRadius: 14, style: .continuous).fill(.black.opacity(0.5)); Image(systemName: "arrow.clockwise").font(.system(size: 17, weight: .bold)).foregroundStyle(.white) } }
    .contentShape(Rectangle()).onTapGesture { if b.trouble != nil { b.start() } }
    .accessibilityElement(children: .ignore).accessibilityLabel(b.trouble != nil ? L("\(b.name) ยังไปไม่ถึง แตะเพื่อลองอีกครั้ง", "\(b.name) did not get there. Try again") : waits ? L("กำลังอัปโหลด \(b.name)", "Uploading \(b.name)") : b.name).accessibilityAddTraits(b.trouble != nil ? .isButton : [])
    .overlay(alignment: .topTrailing) {
      Button { withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.16)) { w.drop(b) } } label: { Image(systemName: "xmark").font(.system(size: 9, weight: .bold)).foregroundStyle(T.onText).frame(width: 20, height: 20).background(T.text, in: .circle).padding(4).frame(width: 40, height: 40, alignment: .topTrailing).contentShape(Rectangle()) }
        .buttonStyle(.plain).hand().accessibilityLabel(L("เอาออก \(b.name)", "Remove \(b.name)"))
    }
  }
}

/// what one says to them: by voice, or typed
private struct Says: View {
  let desk: Desk, w: Watch, s: Session, name: String
  var body: some View { if let v = VoiceDoor.shared.at(w) { VoiceBar(name: name, tint: RGB(desk.face(s).color).color, v: v) } else { WriteBack(desk: desk, w: w, s: s, name: name) } }
}

/// Writes back to whoever is looked at, with pictures and files. While the field is empty its button listens (VoiceTalk.swift), and while the cat works it stops it
private struct WriteBack: View {
  let desk: Desk, w: Watch, s: Session, name: String
  var body: some View {
    @Bindable var w = w
    let size = Role.chat.size, line = ComposerField.line(size), isEmpty = w.draft.allSatisfy(\.isWhitespace) && w.bags.isEmpty, tall: CGFloat = 44
    let isCard = w.asks?.question == w.asks?.card.map { [$0.id] }, takes = w.asks?.options.contains { $0.text == true } == true
    let hint = w.asks == nil ? L("ถึง \(name)", "Message \(name)") : isCard ? L("ไม่อนุญาต เพราะ…", "Do not allow it, because …") : takes ? L("ตอบด้วยคำของคุณเอง", "Answer in your own words") : L("แตะเลือกคำตอบด้านบน", "Choose an answer above")
    // (what is on its way is not stopped by the button that would send more)
    let does: (symbol: String, words: String, isOn: Bool, then: () -> Void) = !isEmpty ? ("arrow.up", L("ส่ง", "Send"), true, { w.send(desk.reach) }) : w.asks != nil ? ("arrow.up", L("ส่ง", "Send"), false, {}) : Mood(s) == .works ? ("stop.fill", L("หยุด \(name)", "Stop \(name)"), true, { w.stops(desk.reach) }) : ("waveform", L("คุยด้วยเสียง", "Talk instead of typing"), true, { VoiceDoor.shared.open(w, desk.reach) })
    var keys: ComposerKeys { var k = ComposerKeys { w.send(desk.reach) }; k.escape = { desk.fold(w); return true }; return k }
    VStack(alignment: .leading, spacing: 8) {
      if let p = w.problem { HStack(alignment: .firstTextBaseline, spacing: 7) { Image(systemName: "exclamationmark.circle.fill").font(.system(size: 13)).foregroundStyle(T.danger); Txt(p, .small, T.danger).fixedSize(horizontal: false, vertical: true) }.padding(.horizontal, 6) }
      if !w.bags.isEmpty { ScrollView(.horizontal) { HStack(spacing: 8) { ForEach(w.bags) { BagView(w: w, b: $0) } }.padding(.horizontal, 4).thinScrollers() }.scrollIndicators(.hidden).fixedSize(horizontal: false, vertical: true) }
      HStack(alignment: .bottom, spacing: 8) {
        HStack(alignment: .bottom, spacing: 4) {
          plus.padding(.bottom, 5).disabled(w.asks != nil).opacity(w.asks == nil ? 1 : 0.35)
          ComposerField(text: $w.draft, focus: w.focus, placeholder: hint, size: size, color: T.text, hint: T.text3, maxHeight: line * 6, keys: keys, onFiles: { w.attach($0, desk.reach) }).padding(.vertical, (tall - line) / 2)
          Button(action: does.then) { Image(systemName: does.symbol).font(.system(size: 15, weight: .bold)).foregroundStyle(does.isOn ? T.onText : T.text3).frame(width: 34, height: 34).background(does.isOn ? T.text : T.ink(0.1), in: .circle).contentShape(Circle()) }
            .buttonStyle(.plain).hand(does.isOn).disabled(!does.isOn).padding(.bottom, 5).accessibilityLabel(does.words)
        }.padding(.leading, 5).padding(.trailing, 5).frame(minHeight: tall).background(T.ink(0.06), in: .rect(cornerRadius: tall / 2, style: .continuous)).overlay(RoundedRectangle(cornerRadius: tall / 2, style: .continuous).strokeBorder(T.ink(0.14), lineWidth: 1))
      }
    }.padding(.horizontal, 12).padding(.vertical, 11).moves(.easeOut(duration: 0.18), w.bags.count)
      .modifier(FieldMoons(desk: desk, w: w, s: s))
  }
  /// a picture or a file: camera, photos and files on an iPad, a file on a Mac. Pasting one into the field, or dropping it on the card, does the same
  private var plus: some View {
    let mark = Image(systemName: "plus").font(.system(size: 17, weight: .medium)).foregroundStyle(T.text).frame(width: 34, height: 34).contentShape(Circle())
    return AttachMenu(add: { name, fetch in w.attach(name, nil, desk.reach, fetch) }, done: { w.focus.take() }) { mark }.tint(T.text)
  }
}


