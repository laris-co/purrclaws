import OracleCore
import OracleKit
import SwiftUI

/// The pinned ones: this line is the person's own, and nobody comes into it by itself. They stand over the page and not in it, so they stay where they are while it scrolls
struct PinBar: View {
  let desk: Desk, pins: [Placed]
  @Environment(\.isNarrow) private var narrow
  var body: some View {
    HStack(spacing: 10) {
      HomeButton(desk: desk, size: Hand.pin).padding(.trailing, 4)
      PinSwitch(desk: desk).padding(.horizontal, -12)
      ScrollView(.horizontal) { HStack(spacing: 8) { ForEach(pins) { p in PinChip(desk: desk, p: p).onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Desk.space)) } action: { desk.taking.frames[p.session.spot] = $0 } } }.thinScrollers() }.scrollIndicators(.hidden).scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Desk.space)) } action: { desk.taking.bar = $0 }.onDisappear { desk.taking.bar = nil }
        .onChange(of: pins.map(\.session.spot), initial: true) { _, now in desk.taking.order = now }
    }.padding(.leading, narrow ? 24 : 40).padding(.trailing, narrow ? 12 : 24).padding(.bottom, 12).overlay(alignment: .bottom) { Rectangle().fill(T.line).frame(height: 1) }
  }
}

private struct PinChip: View {
  let desk: Desk, p: Placed
  @State private var over = false
  var body: some View {
    let s = p.session, mood = Mood(s), name = desk.names[s.id] ?? s.soul, heat = desk.heat(s)
    Button { desk.look(s) } label: {
      HStack(spacing: 8) {
        FaceView(desk.face(s), size: Hand.tiny + 4).overlay { if mood == .works { SpinArc(mood.ink, width: 2, part: 0.35, seconds: 1.6).padding(-3) } }
          .overlay(alignment: .bottomTrailing) { if mood != .works { Circle().fill(mood.ink).frame(width: 8, height: 8).padding(2).background(T.card, in: .circle).offset(x: 3, y: 3) } }
        Txt(name, .small.weight(.medium), T.text).lineLimit(1)
        Txt(p.workspace.name, .small, T.text2).lineLimit(1)
        if let heat { HeatBadge(heat: heat, ground: T.card).padding(.horizontal, -2) }
      }.padding(.leading, 7).padding(.trailing, 13).frame(height: Hand.pin).background(T.card, in: .capsule).overlay(Capsule().fill(T.ink(over ? 0.06 : 0))).contentShape(Capsule())
    }.holdable().hand().onHover { over = $0 }.holds(desk, s).accessibilityLabel("\(name), \(p.workspace.name), \(mood.words)" + (heat.map { ", " + $0.spoken } ?? ""))
  }
}

/// In which order those at work stand: the newest in front. Whoever begins to work, or to wait for the person, is new. One who stops stays for a moment, because most of them go on at once; and
/// one who goes on soon has the place it had
@MainActor final class InFront {
  /// so long somebody who has stopped still stands there, and so long its place is kept, seconds
  static let stays = 20.0, keeps = 120.0
  private struct Place { var since: Double, began: Double, mood: Mood, left: Double? = nil, isGuess = false }
  private var places: [String: Place] = [:]
  private var shown: [Busy] = []
  private var isSettled = false
  /// when the next one goes, seconds from now
  private(set) var next: Double?

  /// isMet: its computer has answered before; else it was there before we came, and stands where its own time puts it (asks: until every computer has said who is there). again: somebody who has
  /// stopped, as it is now
  func stand(_ now: [Busy], still: Bool, asks: Bool, isMet: (Busy) -> Bool, began: (Busy) -> Double, again: (String) -> Busy?) -> [Busy] {
    let at = Date.now.timeIntervalSince1970, ids = Set(now.map(\.id)), guesses = !isSettled
    isSettled = !asks
    for b in now {
      let mood = Mood(b.first)
      guard var p = places[b.id] else { let t = began(b) / 1000; places[b.id] = Place(since: isMet(b) ? at : min(t, at), began: t, mood: mood, isGuess: !isMet(b)); continue }
      if guesses, p.isGuess { p.began = began(b) / 1000; p.since = min(p.began, at) }
      // (one who comes back to ask something is new, however soon)
      if let left = p.left { if at - left > Self.keeps || mood == .needs && p.mood != mood { p.since = at }; p.left = nil } else if p.mood != mood { p.since = at; p.isGuess = false }
      p.mood = mood
      places[b.id] = p
    }
    for (id, p) in places where !ids.contains(id) { if let left = p.left { if at - left > Self.keeps { places[id] = nil } } else { places[id]!.left = at } }
    let going = places.filter { $1.left.map { at - $0 < Self.stays } ?? false }
    next = going.values.compactMap { $0.left.map { $0 + Self.stays - at } }.min()
    var all = sorted(now + going.keys.compactMap(again), began: began)
    if still {
      // (whoever stands there stays there, also one who would go; and who is new waits behind them)
      let fresh = Dictionary(all.map { ($0.id, $0) }) { a, _ in a }, there = Set(shown.map(\.id))
      all = shown.map { fresh[$0.id] ?? again($0.id) ?? $0 } + all.filter { !there.contains($0.id) }
    }
    shown = all
    return all
  }
  func sorted(_ all: [Busy], began: (Busy) -> Double) -> [Busy] {
    all.map { b in (b, places[b.id].map { ($0.since, $0.began) } ?? (.infinity, began(b) / 1000)) }.sorted { a, b in
      // (whoever waits for the person stands before all who only work)
      let (x, y) = (Mood(a.0.first) == .needs, Mood(b.0.first) == .needs)
      return x != y ? x : (b.1.0, b.1.1, a.0.id) < (a.1.0, a.1.1, b.0.id)
    }.map(\.0)
  }
}

/// Who works at this moment or waits for the person, large. Who waits stands first, and then the newest: it comes in at the left and pushes the others on. Nobody who works is ever hidden: where
/// one row is full, there is another. (From five rows on the rest are behind "+3", where one finds everybody by name.) Behind a thin line stand up to three whom one talks to a lot (Talks.swift), and up to three who stopped last, in the room that is left. Nobody within a day: nothing stands here
struct Working: View {
  let desk: Desk, width: CGFloat
  @State private var over = false
  /// those who stopped last, as they stood when the pointer came: nobody changes places under it
  @State private var stood: [Busy]?
  @Environment(\.isNarrow) private var narrow
  var body: some View {
    let still = over || desk.menu.isOpen, all = desk.line(still: still), ids = Set(all.map(\.id)), late = (still ? stood : nil).map { $0.filter { !ids.contains($0.id) } } ?? desk.behind(all)
    if !all.isEmpty || !late.isEmpty { line(all, late).onChange(of: over) { stood = over ? late : nil } }
  }
  private enum Cell: Identifiable { case work(Busy), more(Int), rest(Busy); var id: String { switch self { case .work(let b), .rest(let b): b.id; case .more: "more" } } }
  /// one row of them. first: whoever stands behind the thin line; isBehind: there is somebody at work before it
  private func cellsRow(_ row: [Cell], _ one: CGFloat, _ gap: CGFloat, _ first: String?, _ isBehind: Bool) -> some View {
    HStack(alignment: .top, spacing: gap) {
              ForEach(row) { c in
                switch c {
                case .work(let b): Orbit(desk: desk, b: b, one: one).transition(.asymmetric(insertion: .move(edge: .leading).combined(with: .opacity), removal: .opacity))
                case .more(let n): More(desk: desk, n: n).frame(width: one).transition(.opacity)
                // (a face and its name need all of their width: the thin line stands in the gap)
                case .rest(let b): Orbit(desk: desk, b: b, one: one, stopped: desk.said(b.first), isFaint: Date.now.timeIntervalSince1970 * 1000 - desk.talkedLast(b) > Desk.fades).transition(.opacity)
                  .overlay(alignment: .topLeading) { if b.id == first, isBehind { Rectangle().fill(T.ink(0.16)).frame(width: 1, height: Hand.face).offset(x: -gap / 2 - 0.5, y: 6) } }
                }
              }
            }
  }
  private func line(_ all: [Busy], _ late: [Busy]) -> some View {
    let moods = desk.busy.flatMap(\.all).map { Mood($0.session) }, needs = moods.count { $0 == .needs }, works = moods.count - needs, open = desk.showsWork
    let side: CGFloat = narrow ? 24 : 40, gap: CGFloat = narrow ? 6 : 10, inside = width - 2 * side, full: CGFloat = narrow ? 104 : Hand.orbit
    // (a little closer where that lets one more stand there)
    let room = min(9, max(2, Int((inside + gap) / (full * (narrow ? 1 : 0.92) + gap)))), one = min(full, (inside - gap * CGFloat(room - 1)) / CGFloat(room))
    let most = room * 5, shown = all.count > most ? Array(all.prefix(most - 1)) : all, more = all.count - shown.count, taken = shown.count + (more > 0 ? 1 : 0)
    // (who rests has what is left of the last row, and a row of its own only where nobody works)
    // The last row goes on sideways with whom one talked to last. Those at work never leave the sight for that: they fill rows, and only what is behind them is drawn in
    let isWhole = taken > 0 && taken % room == 0, after = isWhole ? [] : late
    let cells: [Cell] = shown.map { .work($0) } + (more > 0 ? [.more(more)] : []), filled = isWhole ? cells.count : cells.count / room * room
    let rows = stride(from: 0, to: filled, by: room).map { Array(cells[$0..<min(filled, $0 + room)]) }, last = Array(cells[filled...]) + after.map { .rest($0) }
    return VStack(alignment: .leading, spacing: 14) {
      Button { withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.2)) { desk.showsWork.toggle() } } label: {
        HStack(spacing: 8) {
          Txt(moods.isEmpty ? L("คุยล่าสุด", "Lately") : L("กำลังทำงาน", "At work"), .team, T.text).fixedSize()
          if works > 0 { Txt("\(works)", .team.weight(.regular), T.text2).monospacedDigit() }
          // (large, whoever waits says so)
          if needs > 0, !open { Txt(L("รอคุณตอบ \(needs)", "\(needs) waiting for you"), .small.weight(.semibold), T.needsText).lineLimit(1).fixedSize().padding(.leading, 4) }
          Spacer(minLength: 8)
          // (the words stand whole, and as many faces as there is room for)
          if !open { let who = (all.isEmpty ? late : all).map(\.first); ViewThatFits(in: .horizontal) { ForEach([Faces.most, 4, 2, 1], id: \.self) { Faces(desk: desk, sessions: who, ground: T.page, most: $0) }; Color.clear.frame(width: 0, height: 1) }.layoutPriority(1) }
          Chevron(open: open).padding(.leading, 4)
          // (as high as with the small faces in it)
        }.frame(height: Hand.tiny + 3).contentShape(Rectangle())
      }.buttonStyle(.plain).hand().accessibilityValue(open ? L("กางอยู่", "unfolded") : "").padding(.horizontal, side).zIndex(1)
      if open {
        VStack(alignment: .leading, spacing: 20) {
          ForEach(Array(rows.enumerated()), id: \.offset) { _, row in cellsRow(row, one, gap, after.first?.id, !shown.isEmpty).padding(.horizontal, side) }
          if !last.isEmpty {
            ScrollView(.horizontal) { cellsRow(last, one, gap, after.first?.id, !shown.isEmpty).padding(.vertical, 24).padding(.horizontal, side) }
              .scrollIndicators(.hidden).scrollBounceBehavior(.basedOnSize, axes: .horizontal).padding(.vertical, -24)
          }
        }.modifier(Pushed(by: shown.map(\.id) + ["\(more > 0)"] + after.map(\.id))).padding(.vertical, 24).frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle()).onHover { over = $0 }
      }
    // (folded it is one line, and its words stand as high as unfolded: so nothing jumps from page to page)
    }.padding(.top, 18).padding(.bottom, open ? 22 : 18).overlay(alignment: .top) { Rectangle().fill(T.line).frame(height: 1).padding(.horizontal, narrow ? 8 : 24) }
  }
}
/// somebody new comes in at the left, and the others make room. With less motion the new line comes up in the place of the old one
private struct Pushed: ViewModifier {
  let by: [String]
  func body(content: Content) -> some View {
    if Motion.isLess { ZStack { content.id(by).transition(.opacity) }.animation(.easeOut(duration: 0.2), value: by) } else { content.animation(.easeOut(duration: 0.25), value: by) }
  }
}
/// the others at work for whom there is no room, as large as a face: a press shows them all, and finds one by name
private struct More: View {
  let desk: Desk, n: Int
  @State private var over = false
  var body: some View {
    Button { desk.seeks() } label: {
      VStack(spacing: 0) {
        Text("+\(n)").font(.system(size: 21, weight: .semibold)).monospacedDigit().foregroundStyle(T.text).frame(width: Hand.face, height: Hand.face).background(T.ink(over ? 0.13 : 0.08), in: .circle)
        Txt(L("ดูทั้งหมด", "See all"), .row, T.text2).lineLimit(1).padding(.top, 8)
      }.frame(maxWidth: .infinity).contentShape(Rectangle())
    }.buttonStyle(.plain).hand().onHover { over = $0 }.accessibilityLabel(L("อีก \(n) ตัวที่กำลังทำงาน", "\(n) more at work"))
  }
}

extension Hand {
  static let small: CGFloat = 15, line: CGFloat = 27
}

/// One cat, large, in a ring that turns, with its chats as small moons on the ring, in the colours of what goes on there. Everybody is as wide as everybody else
private struct Orbit: View {
  let desk: Desk, b: Busy, one: CGFloat
  /// it rests: when it stopped, ms
  var stopped: Double? = nil
  /// one has not talked with it for a while: it stands there in grey
  var isFaint = false
  var body: some View {
    OrbitFace(desk: desk, b: b, spots: desk.spots(of: b.first), stopped: stopped).grayscale(isFaint ? 1 : 0).opacity(isFaint ? 0.6 : 1)
      .frame(width: one).padding(.vertical, 6).background { if desk.isLooked(b) { RoundedRectangle(cornerRadius: 20, style: .continuous).fill(T.ink(0.08)).overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(T.ink(0.22), lineWidth: 1)) } }.padding(.vertical, -6)
  }
}

/// the face of one at work, its name and where it is
private struct OrbitFace: View {
  let desk: Desk, b: Busy, spots: [Spot], stopped: Double?
  @State private var over = false
  var body: some View {
    let s = b.first, mood = Mood(s), name = desk.names[s.id] ?? s.soul, size = Hand.face, heat = desk.heats[b.id] ?? desk.heat(s), about = s.about
    Button { desk.look(b) } label: {
      VStack(spacing: 0) {
        ZStack {
          if mood == .works { Comet(T.works) } else { Circle().strokeBorder(mood.ink, lineWidth: 3) }
          FaceView(desk.face(s), size: size - 16)
          if spots.count > 1 { Dots(spots: spots, r: size / 2 - 1.5) }
        }.frame(width: size, height: size).overlay(alignment: .topTrailing) { if mood == .needs { Image(systemName: "exclamationmark.circle.fill").font(.system(size: 19)).symbolRenderingMode(.palette).foregroundStyle(.white, T.needs).background(T.page, in: .circle) } }.overlay(alignment: .topLeading) { if let heat { HeatBadge(heat: heat, ground: T.page).offset(x: -5, y: -2) } }
          .scaleEffect(over ? 1.04 : 1).animation(.easeOut(duration: 0.14), value: over)
        Txt(name, .row.weight(.semibold), T.text).lineLimit(1).truncationMode(.middle).padding(.top, 8)
        if let stopped { Txt(Self.ago(stopped), .small, T.text2).lineLimit(1).fixedSize() } else { Txt(mood != .works || about.isEmpty ? mood.words : about, .small, mood == .needs ? T.needsText : mood == .works ? T.worksText : T.text2).lineLimit(1) }
        HStack(spacing: 4) { Image(systemName: b.all[0].workspace.symbol).font(.system(size: 10.5)).foregroundStyle(T.text3); Txt(b.hosts, .small, T.text2).lineLimit(1) }.padding(.top, 1)
      }.frame(maxWidth: .infinity).contentShape(Rectangle())
    }.holdable().hand().onHover { over = $0 }.holds(desk, s, from: .face).accessibilityLabel([name, b.hosts, mood.words, about, heat?.spoken ?? ""].filter { !$0.isEmpty }.joined(separator: ", "))
  }
}

extension OrbitFace {
  /// "just now", "5 min ago"
  fileprivate static func ago(_ ms: Double) -> String { let s = Desk.ago(ms); return Date.now.timeIntervalSince1970 * 1000 - ms < 60_000 ? s : L(s + "ก่อน", s + " ago") }
}

/// all the chats of a cat as small moons on the ring round its face, the newest first
private struct Dots: View {
  let spots: [Spot], r: CGFloat
  /// in a bow below the face, from the right to the left
  private static func angles(_ n: Int) -> [Double] { let step = n > 1 ? min(46, 196 / Double(n - 1)) : 0; return (0..<n).map { 90 - step * Double(n - 1) / 2 + step * Double($0) } }
  var body: some View {
    let all = Self.angles(spots.count), apart = all.count > 1 ? 2 * r * CGFloat(sin((all[1] - all[0]) * .pi / 360)) : 99, size = max(5, min(12, r * 0.29, apart - 4))
    ForEach(Array(zip(spots, all)), id: \.0.id) { p, a in
      Circle().fill(Mood(p.session).ink).frame(width: size, height: size).padding(2.5).background(T.page, in: .circle).offset(x: r * CGFloat(cos(a * .pi / 180)), y: r * CGFloat(sin(a * .pi / 180)))
    }.accessibilityHidden(true)
  }
}

/// what an AI did here a moment ago. It goes by itself, and one can take back what it did
struct ToldBar: View {
  let desk: Desk
  var body: some View {
    GeometryReader { g in
    // (at the foot of a new session stand its buttons. Else it stands on the page, beside whoever is open; where two have taken the whole window it waits until the page is back)
    let top = desk.opener != nil, ground = top ? Ground() : desk.ground(g.size.width)
    ZStack(alignment: top ? .top : .bottom) {
      Color.clear.allowsHitTesting(false)
      if let t = desk.told, !ground.isFull {
        HStack(spacing: 11) {
          FaceView(t.face, size: 28)
          Text("\(Text(t.who).fontWeight(.semibold)) \(t.what)").font(Role.body.font).foregroundStyle(T.text).lineLimit(2)
          if let yes = t.yes { Button(yes.words) { desk.told = nil; yes.then() }.buttonStyle(Pill(kind: .primary, height: 32)).padding(.leading, 6) }
          if let undo = t.undo { Button(L("ย้อน", "Undo")) { undo(); desk.told = nil }.buttonStyle(Pill(height: 32)).padding(.leading, 6) }
          Button { desk.told = nil } label: { Image(systemName: "xmark").font(.system(size: 11, weight: .bold)).foregroundStyle(T.text2).frame(width: 30, height: 32).contentShape(Rectangle()) }.buttonStyle(.plain).hand().accessibilityLabel(L("ปิด", "Close"))
        }.padding(.leading, 12).padding(.trailing, 8).padding(.vertical, 9).background(T.bar, in: .capsule).overlay(Capsule().strokeBorder(T.ink(0.12), lineWidth: 0.5)).shadow(color: .black.opacity(0.25), radius: 18, y: 6)
          .padding(.horizontal, 20).padding(top ? .top : .bottom, top ? 12 : desk.opener == nil ? 82 : 22).transition(.move(edge: top ? .top : .bottom).combined(with: .opacity)).id(t.id)
          .task(id: t.id) { try? await Task.sleep(for: .seconds(t.seconds)); if !Task.isCancelled, desk.told?.id == t.id { desk.told = nil } }
      }
    }.padding(.leading, ground.left).padding(.trailing, ground.right).moves(.easeOut(duration: 0.22), ground.isFull ? nil : desk.told?.id)
    }
  }
}
