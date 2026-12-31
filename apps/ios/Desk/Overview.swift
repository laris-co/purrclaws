import OracleCore
import OracleKit
import SwiftUI

/// where things stand in a row: the ticks of a workspace and of its teams begin on one line
enum Lane {
  static let side: CGFloat = 16, chevron: CGFloat = 24, count: CGFloat = 64
  /// from the left edge of a row to the ticks; the sign of a computer; a session
  static let names: CGFloat = 272, sign: CGFloat = 50, tile: CGFloat = 212, face: CGFloat = 36
}

/// Everything there is, on one page. top: what stands over it
struct Overview<Top: View>: View {
  let desk: Desk
  @ViewBuilder let top: () -> Top
  @State private var over = false
  @State private var heal: CGFloat = 0
  var body: some View {
    let all = desk.rows(under: over), pins = desk.pinsAside ? [] : desk.pins
    GeometryReader { g in
      // whoever is looked at stands beside the page, not on it
      let ground = desk.under(g.size.width), isGone = desk.ground(g.size.width).isFull, room = g.size.width - ground.taken, gut = desk.gutters(room), width = room - gut.left - gut.right, narrow = room < 600, slim = width < 480 || g.size.height < 420
      VStack(spacing: 0) {
        top()
        if !pins.isEmpty { PinBar(desk: desk, pins: pins) }
        ScrollViewReader { to in
          ScrollView {
            VStack(alignment: .leading, spacing: 0) {
              Color.clear.frame(height: 0).id("top")
              Summary(desk: desk, width: width).padding(.top, pins.isEmpty ? 0 : 12)
              Working(desk: desk, width: min(1100, width))
              if desk.isFirst { SoundingLine(desk: desk) }
              VStack(spacing: 0) {
                switch desk.page {
                case .teams: ForEach(all) { MachineRow(desk: desk, m: $0) }
                case .chats: ChatsPage(desk: desk)
                case .tasks: JobsPage(desk: desk)
                }
              }.padding(.horizontal, narrow ? 8 : 24).onHover { over = $0 }
              if !all.isEmpty { foot(narrow) }
            }.frame(minWidth: 0, maxWidth: 1100, alignment: .leading).frame(minWidth: 0, maxWidth: .infinity).thinScrollers()
          }
          .contentMargins(.bottom, desk.covers(ground), for: .scrollContent)
          .onChange(of: desk.reach.board.looked, initial: true) { desk.reread() }.onChange(of: desk.reach.board.souls) { desk.seesWhoStops() }
          .onChange(of: desk.page) { if desk.fresh == nil { to.scrollTo("top", anchor: .top) } }
          .onChange(of: desk.isFirst, initial: true) { if desk.isFirst { desk.comesHome() } }
          .onChange(of: desk.homes) { withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.25)) { to.scrollTo("top", anchor: .top) } }
          .onChange(of: desk.fresh) { if let f = desk.fresh { withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.3)) { to.scrollTo(f, anchor: .center) } } }
        }
      }.padding(.leading, ground.left + gut.left + heal).padding(.trailing, ground.right + gut.right).opacity(isGone ? 0 : 1).allowsHitTesting(!isGone).accessibilityHidden(isGone).moves(.spring(duration: 0.34, bounce: 0.06), "\(ground) \(isGone) \(gut)")
        // (Seen on 31 Dec 2026: a card was drawn from the left to the right, and the page stood where it had been, half under it. An animation that was broken off leaves its last picture. So a
        // moment after every such way the page is laid once more, without one)
        .task(id: "\(ground) \(gut)") { try? await Task.sleep(for: .seconds(0.6)); guard !Task.isCancelled else { return }; var t = Transaction(); t.disablesAnimations = true; withTransaction(t) { heal = heal == 0 ? 0.02 : 0 } }
        .environment(\.isNarrow, narrow).environment(\.isSlim, slim).environment(\.isRoomy, width >= 900)
    }
  }
  private func foot(_ narrow: Bool) -> some View {
    HStack { if desk.isFirst { Txt(L("หนึ่งขีด = แมวหนึ่งตัว", "One tick = one cat"), .small, T.text2); Spacer(minLength: 12); if !narrow { Txt(L("กดค้างที่ทีมเพื่อส่งถึงทุกตัว กดค้างที่แมวเพื่อดูเมนู", "Hold a team to message everybody in it, and a cat for its menu"), .small, T.text2) } } }
      .padding(.horizontal, narrow ? 24 : 40).padding(.top, 22).padding(.bottom, 26)
  }
}

/// the one number, what they all do, and the way to one more; and the bar. The same on every page: only the number is the page's own
private struct Summary: View {
  let desk: Desk, width: CGFloat
  @Environment(\.isNarrow) private var narrow
  @Environment(\.dynamicTypeSize) private var reader
  var body: some View {
    let cats = desk.cats, known = !desk.reach.board.accounts.isEmpty, plan = BarPlan(tasks: desk.openJobs.count, moods: MoodLine.widths(cats, reader), width: width), (n, what, about) = figures(cats)
    VStack(alignment: .leading, spacing: narrow ? 16 : 26) {
      HStack(alignment: .bottom, spacing: narrow ? 12 : 16) {
        Text(known ? "\(n)" : "…").tracking(narrow ? -3 : -4).foregroundStyle(T.text).figures(narrow ? Role.totalNarrow : .total).contentTransition(.numericText()).moves(.easeOut(duration: 0.25), n)
        VStack(alignment: .leading, spacing: 0) {
          Txt(what, .beside, T.text).lineLimit(1).minimumScaleFactor(0.7)
          Txt(known ? about : L("กำลังถาม", "asking"), .beside.weight(.regular), T.text2).lineLimit(1).minimumScaleFactor(0.7)
        }.padding(.bottom, narrow ? 2 : 8)
        Spacer(minLength: 8)
        // (it stands with the pins; where there are none, here. On a phone that is at home already there is no room for it)
        if desk.pinsAside || desk.pins.isEmpty, !(width < 440 && desk.isFirst) { HomeButton(desk: desk, size: narrow ? 36 : 44).padding(.trailing, narrow ? -2 : 2).padding(.bottom, narrow ? 2 : 8) }
        HStack(spacing: 8) {
          if known { SeekButton(desk: desk) }
          Button { desk.start() } label: { HStack(spacing: 7) { Image(systemName: "plus").font(.system(size: 13, weight: .bold)); if !narrow { Text(L("แชตใหม่", "New chat")) } } }.buttonStyle(Pill(kind: .primary, height: 44)).help("⌘N").accessibilityLabel(L("แชตใหม่", "New chat")).disabled(!known)
        }.padding(.bottom, narrow ? 2 : 8)
      }.accessibilityElement(children: .contain)
      if plan.isBelow { MoodLine(all: cats); if known { PageSwitch(desk: desk, plan: plan) } }
      else { HStack(alignment: .center, spacing: 0) { MoodLine(all: cats).frame(width: max(0, plan.beside), alignment: .leading); Spacer(minLength: 0); if known { PageSwitch(desk: desk, plan: plan) } } }
    }.padding(.horizontal, BarPlan.side(narrow)).padding(.bottom, narrow ? 18 : 26)
  }
  private func figures(_ cats: [Session]) -> (Int, String, String) {
    switch desk.page {
    case .teams: let n = desk.machines.filter { !$0.isLoose }.flatMap(\.crews).count; return (cats.count, L("แมว", cats.count == 1 ? "cat" : "cats"), L("ใน \(n) ทีม", n == 1 ? "in 1 team" : "in \(n) teams"))
    case .chats: let n = desk.chats.count; return (n, L("แชต", n == 1 ? "chat" : "chats"), L("ล่าสุดอยู่บนสุด", "the last one on top"))
    case .tasks: let n = desk.openJobs.count; return (n, L("งานที่ยังไม่เสร็จ", n == 1 ? "task to do" : "tasks to do"), L("จากทั้งหมด \(desk.reach.board.jobs.count)", "of \(desk.reach.board.jobs.count)"))
    }
  }
}

/// one tick for each session, the most pressing ones first
struct Ticks: View {
  let sessions: [Session], height: CGFloat
  var body: some View {
    let moods = sessions.map(Mood.init).sorted { $0.rawValue < $1.rawValue }
    Canvas { c, z in
      // ten points for each, and closer together when there are more than fit
      let pitch = min(10, z.width / CGFloat(max(1, moods.count))), w = max(1.5, pitch * 0.7)
      for (i, m) in moods.enumerated() { c.fill(Path(roundedRect: CGRect(x: CGFloat(i) * pitch, y: 0, width: w, height: z.height), cornerRadius: min(2, w / 2)), with: .color(m.ink)) }
    }.frame(height: height)
    // (those at work stand together: one light behind them all)
    .background(alignment: .leading) {
      let n = moods.count { $0 == .works }, before = moods.count { $0 == .needs }
      if n > 0 { GeometryReader { g in let pitch = min(10, g.size.width / CGFloat(max(1, moods.count))); Glow(T.works).frame(width: max(2, CGFloat(n) * pitch - pitch * 0.3), height: height).offset(x: CGFloat(before) * pitch) }.allowsHitTesting(false) }
    }.accessibilityElement().accessibilityLabel(Mood.allCases.filter { m in moods.contains(m) }.map { m in "\(moods.count { $0 == m }) \(m.words)" }.joined(separator: ", "))
  }
}

/// who is in a folded team: a few faces, and how many more
struct Faces: View {
  let desk: Desk, sessions: [Session]
  var ground = T.well, most = Self.most
  static let most = 6
  var body: some View {
    let first = sessions.prefix(most), more = sessions.count - first.count
    HStack(spacing: 6) {
      HStack(spacing: -7) { ForEach(first) { s in FaceView(desk.face(s), size: Hand.tiny).padding(1.5).background(ground, in: .circle) } }
      if more > 0 { Txt("+\(more)", .small, T.text2).monospacedDigit().fixedSize() }
    }.accessibilityHidden(true)
  }
  static func width(_ n: Int) -> CGFloat { CGFloat(min(n, most)) * (Hand.tiny - 4) + (n > most ? 34 : 4) }
}

private struct MachineRow: View {
  let desk: Desk, m: Machine
  @Environment(\.isNarrow) private var narrow
  var body: some View {
    let some = !m.sessions.isEmpty || m.crews.count > 1, open = desk.isOpen(m) && some
    VStack(spacing: 0) {
      Hover("machine:" + m.id) { over in
        HStack(spacing: 0) {
          Button { if some { desk.turn(m.id) } } label: { (narrow ? AnyView(tight(open)) : AnyView(wide(open))).padding(.leading, Lane.side).frame(maxHeight: .infinity).contentShape(Rectangle()) }
            .holdable().hand(some).calls(desk, m).accessibilityLabel("\(m.name), \(about), \(m.sessions.count)").accessibilityValue(open ? L("กางอยู่", "unfolded") : "")
          if m.id != Place.rooms { Plus(words: L("แชตใหม่ใน \(m.name)", "New chat in \(m.name)"), quiet: false) { desk.start(m, m.only) }.padding(.leading, narrow ? 10 : 20).padding(.trailing, Lane.side) }
        }.frame(height: narrow ? Hand.machine + 8 : Hand.machine).background(RoundedRectangle(cornerRadius: 14).fill(T.ink(over && !open ? 0.03 : 0)).padding(.vertical, 6))
          .swiped(desk, "machine:" + m.id, desk.deeds(call: { desk.call(m) }, start: m.id == Place.rooms ? nil : { desk.start(m, m.only) }))
      }
      if open {
        VStack(spacing: 0) { if let c = m.only { People(desk: desk, c: c).padding(.top, 4) } else { ForEach(m.crews) { CrewRow(desk: desk, m: m, c: $0) } } }.padding(.vertical, 6).background(T.well, in: .rect(cornerRadius: 16, style: .continuous)).padding(.bottom, 14)
      }
    }.overlay(alignment: .top) { Rectangle().fill(T.line).frame(height: 1) }
  }
  private func wide(_ open: Bool) -> some View {
    HStack(spacing: 0) {
      HStack(spacing: 0) { Chevron(open: open); sign; VStack(alignment: .leading, spacing: 0) { Txt(m.name, .machine, T.text).lineLimit(1); aside }.padding(.leading, 12); Spacer(minLength: 8) }.frame(width: Lane.names)
      Ticks(sessions: m.sessions, height: 26).overlay(alignment: .trailing) { if !open { FacesBeside(desk: desk, all: m.sessions) } }; count.frame(width: Lane.count, alignment: .trailing)
    }
  }
  private func tight(_ open: Bool) -> some View {
    HStack(spacing: 0) {
      Chevron(open: open)
      sign.padding(.trailing, 12)
      VStack(alignment: .leading, spacing: 6) { HStack(alignment: .firstTextBaseline, spacing: 8) { Txt(m.name, .machine, T.text).lineLimit(1); aside }; Ticks(sessions: m.sessions, height: 18) }
      count.fixedSize().padding(.leading, 14)
    }
  }
  private var sign: some View { Image(systemName: m.symbol).font(.system(size: Lane.sign * 0.4, weight: .regular)).foregroundStyle(T.text).frame(width: Lane.sign, height: Lane.sign).background(T.ink(0.07), in: .rect(cornerRadius: 12, style: .continuous)).accessibilityHidden(true) }
  private var aside: some View { Txt(about, .small, T.text2).lineLimit(1) }
  private var count: some View { Txt("\(m.sessions.count)", .count, T.text).monospacedDigit() }
  private var about: String {
    if m.id == Place.others { return L("แชตที่ไม่ใช่ของแมวในทีม", "chats of nobody in a team") }
    if m.id == Place.rooms { return L("คุยพร้อมกันหลายตัว", "several cats at once") }
    let works = m.sessions.count(.works), needs = m.sessions.count(.needs), n = m.crews.count
    let what = [needs > 0 ? L("รอคุณ \(needs)", "\(needs) waiting for you") : nil, works > 0 ? L("กำลังทำ \(works)", "\(works) at work") : nil].compactMap { $0 }
    return ([n > 1 ? L("\(n) ทีม", "\(n) teams") : nil].compactMap { $0 } + (what.isEmpty ? [L("ว่างอยู่ทุกตัว", "all of them are free")] : what)).joined(separator: " · ")
  }
}

private struct CrewRow: View {
  let desk: Desk, m: Machine, c: Crew
  @Environment(\.isNarrow) private var narrow
  var body: some View {
    let open = desk.isOpen(c)
    VStack(spacing: 0) {
      Hover("crew:" + c.id) { over in
        HStack(spacing: 0) {
          Button { desk.turn(c.id) } label: {
            HStack(spacing: 0) {
              HStack(spacing: 0) {
                Chevron(open: open)
                Image(systemName: "person.2").font(.system(size: 13, weight: .medium)).foregroundStyle(T.text2).frame(width: 28, alignment: .leading).accessibilityHidden(true)
                Txt(c.session, .crew, T.text).lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 8)
              }.frame(width: narrow ? 176 : Lane.names)
              Ticks(sessions: c.sessions, height: narrow ? 14 : 18).overlay(alignment: .trailing) { if !open, !narrow { FacesBeside(desk: desk, all: c.sessions) } }
              Txt("\(c.sessions.count)", .crewCount, T.text).monospacedDigit().frame(width: narrow ? 34 : Lane.count, alignment: .trailing)
            }.padding(.leading, Lane.side).frame(maxHeight: .infinity).contentShape(Rectangle())
          }.holdable().hand().calls(desk, m, c).accessibilityLabel("\(c.session), \(c.sessions.count)").accessibilityValue(open ? L("กางอยู่", "unfolded") : "")
          Plus(words: L("แชตใหม่ใน \(c.session)", "New chat in \(c.session)"), quiet: true) { desk.start(m, c) }.padding(.leading, narrow ? 10 : 20).padding(.trailing, Lane.side)
        }.frame(height: Hand.crew).background(T.ink(over ? 0.03 : 0))
          .swiped(desk, "crew:" + c.id, desk.deeds(call: { desk.call(m, c) }, start: { desk.start(m, c) }))
      }
      if open { People(desk: desk, c: c) }
    }
  }
}

/// everybody in a team, each in a box
private struct People: View {
  let desk: Desk, c: Crew
  @Environment(\.isNarrow) private var narrow
  var body: some View {
    let names = desk.names
    Tiles(least: Lane.tile, gap: 8) { ForEach(c.sessions) { s in Tile(desk: desk, s: s, name: names[s.id] ?? s.soul).id(s.id) } }.padding(.horizontal, narrow ? 10 : Lane.side).padding(.bottom, 10)
  }
}
/// some of those who are in a folded team, at the end of its ticks, where there is room for them
private struct FacesBeside: View {
  let desk: Desk, all: [Session]
  var body: some View {
    GeometryReader { g in if g.size.width > CGFloat(all.count) * 10 + Faces.width(all.count) + 12 { Faces(desk: desk, sessions: all).frame(width: g.size.width, height: g.size.height, alignment: .trailing) } }
  }
}

/// Every chat by the clock, whoever it is with
private struct ChatsPage: View {
  let desk: Desk
  @Environment(\.isNarrow) private var narrow
  @State private var most = 40
  var body: some View {
    let all = desk.chats, names = desk.names
    VStack(alignment: .leading, spacing: 0) {
      if all.isEmpty { Txt(L("ยังไม่มีแชต กด “แชตใหม่” แล้วเลือกแมวสักตัว", "No chat yet. Press “New chat” and choose a cat"), .body, T.text2).padding(.horizontal, narrow ? 16 : 16).padding(.vertical, 26) }
      LazyVStack(spacing: 0) {
        ForEach(all.prefix(most)) { s in
          Hover("chat:" + s.id) { over in
            Button { desk.read(s) } label: {
              HStack(spacing: 13) {
                FaceView(desk.face(s), size: Lane.face + 4).overlay { if Mood(s) == .works { SpinArc(Mood.works.ink, width: 2, part: 0.35, seconds: 1.6).padding(-4) } }
                VStack(alignment: .leading, spacing: 1) {
                  Txt(s.about, .row, T.text).lineLimit(1)
                  HStack(spacing: 5) { Txt(names[s.id] ?? s.soul, .small, T.text2); Txt("·", .small, T.text3); Txt(desk.at(s), .small, T.text3) }.lineLimit(1)
                }
                Spacer(minLength: 8)
                if [.needs, .works, .done].contains(Mood(s)) { Txt(Mood(s).words, .small.weight(.semibold), Mood(s) == .needs ? T.needsText : Mood(s) == .works ? T.worksText : T.done).lineLimit(1).fixedSize() }
                Txt(Desk.ago(desk.said(s)), .small, T.text3).monospacedDigit().lineLimit(1).frame(minWidth: 58, alignment: .trailing)
              }.padding(.horizontal, 16).frame(minHeight: Hand.tile + 8).background(T.ink(over || desk.isLooked(s) ? 0.06 : 0), in: .rect(cornerRadius: 14, style: .continuous)).contentShape(Rectangle())
            }.holdable().hand().holds(desk, s, alone: true)
          }.overlay(alignment: .top) { if s.id != all.first?.id { Rectangle().fill(T.line).frame(height: 1).padding(.leading, 70) } }
        }
      }
      if all.count > most { Button(L("ดูอีก \(min(40, all.count - most))", "Show \(min(40, all.count - most)) more")) { most += 40 }.buttonStyle(Pill(height: Hand.level + 6)).padding(.leading, 16).padding(.top, 12) }
    }.padding(.top, 6)
  }
}

/// One cat: what it does and what it is about. A click brings it to the side, to be read; held, it shows its menu
private struct Tile: View {
  let desk: Desk, s: Session, name: String
  var body: some View {
    let mood = Mood(s), fresh = desk.fresh == s.id, looked = desk.isLooked(s), about = s.about
    Hover("session:" + s.id) { over in
      Button { desk.look(s) } label: {
        HStack(spacing: 11) {
          FaceView(desk.face(s), size: Lane.face)
            // at work: a ring that turns. (The window server turns it, not this app)
            .overlay { if mood == .works { SpinArc(mood.ink, width: 2, part: 0.35, seconds: 1.6).padding(-4) } }
            .overlay(alignment: .bottomTrailing) { if mood != .works { Circle().fill(mood.ink).frame(width: 9, height: 9).padding(2).background(fresh ? T.picked : T.tile, in: .circle).offset(x: 3, y: 3) } }
          VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 5) { Txt(name, .row, T.text).lineLimit(1).truncationMode(.middle); if desk.isPinned(s) { Image(systemName: "pin.fill").font(.system(size: 9)).foregroundStyle(T.text2).accessibilityLabel(L("ปักหมุดไว้", "Pinned")) } }
            // (the colour says what it does: its words stand here only where there is nothing better to tell, or where somebody has to come)
            Txt(mood == .needs || about.isEmpty ? mood.words : about, .small.weight(mood == .needs ? .semibold : .regular), mood == .needs ? T.needsText : mood == .works ? T.worksText : T.text2).lineLimit(1)
          }
          Spacer(minLength: 0)
          if [.done, .free].contains(mood), !s.isNew, case let h = desk.said(s), h > 0 { Txt(Resting.since(h), .small, T.text3).monospacedDigit().lineLimit(1).fixedSize() }
        }.padding(.horizontal, 12).frame(maxWidth: .infinity, minHeight: Hand.tile, alignment: .leading).background(fresh ? T.picked : T.tile, in: .rect(cornerRadius: 13, style: .continuous))
          .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous).fill(T.ink(over ? 0.05 : 0)).strokeBorder(T.ink(looked ? 0.3 : 0), lineWidth: 1.5)).contentShape(.rect(cornerRadius: 13, style: .continuous))
      }.holdable().hand().holds(desk, s).accessibilityLabel([name, mood.words, about].filter { !$0.isEmpty }.joined(separator: ", "))
    }
  }
}

/// boxes of one width, as many beside each other as fit
struct Tiles: Layout {
  let least: CGFloat, gap: CGFloat
  private func columns(_ w: CGFloat) -> (Int, CGFloat) { let n = max(1, Int((w + gap) / (least + gap))); return (n, (w - CGFloat(n - 1) * gap) / CGFloat(n)) }
  func sizeThatFits(proposal p: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
    let w = p.width ?? 600, (n, one) = columns(w), high = subviews.map { $0.sizeThatFits(ProposedViewSize(width: one, height: nil)).height }.max() ?? 0, lines = (subviews.count + n - 1) / n
    return CGSize(width: w, height: CGFloat(lines) * high + CGFloat(max(0, lines - 1)) * gap)
  }
  func placeSubviews(in b: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
    let (n, one) = columns(b.width), lines = max(1, (subviews.count + n - 1) / n), high = (b.height - CGFloat(lines - 1) * gap) / CGFloat(lines)
    for (i, s) in subviews.enumerated() { s.place(at: CGPoint(x: b.minX + CGFloat(i % n) * (one + gap), y: b.minY + CGFloat(i / n) * (high + gap)), proposal: ProposedViewSize(width: one, height: high)) }
  }
}
