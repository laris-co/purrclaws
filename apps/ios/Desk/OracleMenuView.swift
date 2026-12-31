import OracleCore
import OracleKit
import SwiftUI

// How the menu of an oracle looks and where it stands (OracleMenu.swift says what is in it). It lies over the page and changes nothing of it: whoever was pressed gets a rim from here, and
// under a finger the page around it is dimmed. So the page is not laid out anew when it opens. Held, it is a ring of satellites first (Satellites.swift).

extension Hand {
  static let menu: CGFloat = 348, deed: CGFloat = 46, sign: CGFloat = 28, chip: CGFloat = 44, whose: CGFloat = 46, glow: CGFloat = 104
}

/// (a view of its own: the page and everything over it never ask whether a menu is open)
struct MenuLayer: View {
  let desk: Desk
  var body: some View { ZStack { if let o = desk.menu.open { MenuOver(desk: desk, o: o).id(o.id).transition(.opacity) } } }
}

private struct MenuOver: View {
  let desk: Desk, o: OracleMenu.Open
  @State private var out = false
  @Environment(\.dynamicTypeSize) private var reader
  var body: some View {
    let menu = desk.menu
    GeometryReader { g in
      let s = Spread(o: o, thai: Self.isThai(desk, o), k: Role.factor(reader), wide: Hand.menu, line: Hand.deed * Role.factor(reader)), left = s.isLeft(g.size.width), ring = o.look == .ring ? desk.ring(o, in: g.size, Role.factor(reader)) : nil
      ZStack(alignment: .topLeading) {
        around(g.size)
        if let ring { Satellites(desk: desk, o: o, ring: ring.0, all: ring.1, room: g.size) } else if o.look == .list {
          Placed(s: s) {
            MenuCard(desk: desk, o: o, face: desk.face(o.session)).frame(width: min(Hand.menu, g.size.width - 24))
              .scaleEffect(out || Motion.isLess ? 1 : 0.94, anchor: UnitPoint(x: left ? 1 : 0, y: 0.1)).opacity(out ? 1 : 0)
          }
        }
      }
      // (no room for a ring in a window this small: the list, then)
      .onChange(of: ring?.0, initial: true) { if o.look == .ring { menu.ring = ring?.0; if ring == nil, g.size.width > 0 { desk.listsMenu() } } }
    }
    .onAppear { withAnimation(.easeOut(duration: Motion.isLess ? 0.12 : OracleMenu.comes)) { out = true } }
    .background { MenuKeys(isOn: true) { desk.menuKey($0) } }
    .accessibilityAddTraits(.isModal).sensoryFeedback(.impact(weight: .medium), trigger: out).sensoryFeedback(.selection, trigger: menu.over) { _, new in o.isFinger && new != nil }
  }
  private static func isThai(_ desk: Desk, _ o: OracleMenu.Open) -> Bool { MenuWho(desk, o.session).what.isThai }
  /// Beside it: a press there closes it. Under a finger the page is dimmed to a half, not blurred, so one sees whom to hold next; whoever is held stands out of that
  private func around(_ z: CGSize) -> some View {
    let round: CGFloat = o.from == .face ? 20 : 14, shape = RoundedRectangle(cornerRadius: round, style: .continuous), isRing = o.look == .ring
    // (what goes past the bars of a device starts at the edge of its glass, and the box is counted from below them: so only the shade and the way out go there)
    return ZStack(alignment: .topLeading) {
      if o.isFinger || isRing, z.width > 0 { Path { p in p.addRect(CGRect(x: -100, y: -200, width: z.width + 200, height: z.height + 400)); if o.from != .card, !isRing { p.addPath(shape.path(in: o.box)) } }.fill(T.shade, style: FillStyle(eoFill: true)).opacity(out ? (o.isFinger ? 1 : 0.7) : 0).allowsHitTesting(false) }
      if o.from != .card, !isRing { shape.fill(T.ink(0.06)).strokeBorder(T.ink(o.isFinger ? 0.65 : 0.3), lineWidth: o.isFinger ? 1.5 : 1).frame(width: o.box.width, height: o.box.height).offset(x: o.box.minX, y: o.box.minY) }
      Button { desk.menu.close() } label: { Color.clear.contentShape(Rectangle()) }.buttonStyle(.plain).accessibilityLabel(L("ปิดเมนู", "Close the menu"))
        .ignoresSafeArea()
    }
  }

  /// the measures of one that opens, known before it is drawn
  struct Spread {
    let o: OracleMenu.Open, thai: Bool, k: CGFloat, wide: CGFloat, line: CGFloat
    /// from the top of the card to its first line
    var top: CGFloat { 6 + MenuCard.head(thai) * k + (o.spots.count > 1 ? MenuCard.places * k : 0) + MenuCard.rule - (o.spots.count > 1 ? 6 : 0) }
    var least: CGFloat { top + CGFloat(o.rows.count) * line + 12 }
    /// how far beside a finger it stands, and beside a pointer
    var beside: CGFloat { o.from == .face ? 8 : o.isFinger ? 38 : 6 }
    var edge: CGFloat { o.isHeld ? Zones.wide + 4 : 12 }
    func isLeft(_ room: CGFloat) -> Bool { let from = o.from == .face ? o.box.maxX : o.at.x; return from + beside + wide + edge > room && (o.from == .face ? o.box.minX : o.at.x) - beside - wide >= edge }
    func x(_ room: CGFloat, _ w: CGFloat) -> CGFloat {
      let a = o.from == .face ? o.box.minX : o.at.x, b = o.from == .face ? o.box.maxX : o.at.x
      return min(max(edge, isLeft(room) ? a - beside - w : b + beside), max(12, room - edge - w))
    }
    /// At a face at the height of its top; at a tile or a row so high that its first line lies at the height of the finger
    var y: CGFloat { o.from == .face ? o.box.minY : o.at.y - top - line / 2 }
  }
  /// No room below: at a tile its last lines go behind its lower edge first, and only then it moves up, because the first line shall stay beside the finger. It ends 12 above the foot
  struct Placed: Layout {
    let s: Spread
    func sizeThatFits(proposal p: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize { CGSize(width: p.width ?? 0, height: p.height ?? 0) }
    func placeSubviews(in b: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
      guard let v = subviews.first else { return }
      let whole = v.sizeThatFits(ProposedViewSize(width: nil, height: nil)), most = b.height - 24, want = max(12, s.y), room = b.height - 12 - want
      var h = min(whole.height, most), y = want
      if h > room {
        let short = h - room
        if s.o.from == .row, short > s.line / 2 { h = max(min(h, s.least), room); y = min(want, b.height - 12 - h) } else { y = max(12, b.height - 12 - h) }
      }
      v.place(at: CGPoint(x: b.minX + s.x(b.width, whole.width), y: b.minY + y), proposal: ProposedViewSize(width: whole.width, height: h))
    }
  }
}

/// who it is, in a line of what it does and one of where it is
@MainActor struct MenuWho {
  let mood: Mood, what: String, ink: Color, at: String, symbol: String
  init(_ desk: Desk, _ s: Session) {
    let about = s.about
    mood = Mood(s)
    what = mood == .needs || about.isEmpty ? mood.words : about
    ink = switch mood { case .needs: T.needsText; case .works: T.worksText; case .done: T.done; case .free: T.text2 }
    (at, symbol) = (desk.at(s), desk.symbol(of: s))
  }
}

private struct MenuCard: View {
  let desk: Desk, o: OracleMenu.Open, face: Face
  /// how high its parts are: a line of Thai is higher than one of Latin letters
  static func head(_ thai: Bool) -> CGFloat {
    thai ? 90 : 84
  }
  static let places: CGFloat = 89
  static let rule: CGFloat = 13
  @Environment(\.dynamicTypeSize) private var reader
  @State private var isMore = false
  var body: some View {
    let shape = RoundedRectangle(cornerRadius: 18, style: .continuous), glow = RGB(face.color).color
    lines
    .background(alignment: .top) { LinearGradient(colors: [glow.opacity(0.42), glow.opacity(0)], startPoint: .top, endPoint: .bottom).frame(height: Hand.glow) }
    .background(T.bar).clipShape(shape).overlay(shape.strokeBorder(T.ink(0.16), lineWidth: 0.5).allowsHitTesting(false))
    .background { shape.fill(T.bar).shadow(color: .black.opacity(0.5), radius: 26, y: 12) }
    .accessibilityElement(children: .contain).accessibilityLabel(L("เมนูของ \(name)", "Menu of \(name)"))
  }
  private var name: String { desk.names[o.session.id] ?? o.session.soul }
  private var lines: some View {
    let thai = MenuWho(desk, o.session).what.isThai, k = Role.factor(reader), many = o.spots.count > 1
    return VStack(alignment: .leading, spacing: 0) {
      whose.frame(height: Self.head(thai) * k)
      if many { places.frame(height: Self.places * k, alignment: .top) }
      Self.line.padding(.top, many ? -6 : 0)
      ScrollView {
        VStack(alignment: .leading, spacing: 0) {
          ForEach(o.rows) { row($0) }
        }.thinScrollers()
      }.scrollBounceBehavior(.basedOnSize).scrollIndicators(.never)
        .onScrollGeometryChange(for: Bool.self) { $0.contentOffset.y + $0.containerSize.height < $0.contentSize.height - 4 } action: { isMore = $1 }
        .mask { VStack(spacing: 0) { Color.black; LinearGradient(colors: [.black, .black.opacity(isMore ? 0.12 : 1)], startPoint: .top, endPoint: .bottom).frame(height: 44) } }
    }.padding(6)
  }
  static var line: some View { Rectangle().fill(T.ink(0.12)).frame(height: 1).padding(.horizontal, 10).padding(.vertical, 6).accessibilityHidden(true) }
  private var whose: some View {
    let w = MenuWho(desk, o.session)
    return HStack(spacing: 13) {
      MenuFace(face: face, mood: w.mood, size: Hand.whose)
      VStack(alignment: .leading, spacing: 0) {
        Txt(name, .crew, T.text).lineLimit(1)
        Txt(w.what, .small.weight(.medium), w.ink).lineLimit(1)
        HStack(spacing: 5) { Image(systemName: w.symbol).font(.system(size: 12)).foregroundStyle(T.text3); Txt(w.at, .small, T.text2).lineLimit(1) }
      }
      Spacer(minLength: 0)
    }.padding(.horizontal, 8).padding(.top, 2).frame(maxHeight: .infinity).accessibilityElement(children: .combine)
  }
  /// its other chats: a press goes there
  private var places: some View {
    let n = o.spots.count, some = n > OracleMenu.mostPlaces ? Array(o.spots.prefix(OracleMenu.mostPlaces)) : o.spots, ids = desk.placeIDs(o)
    return VStack(alignment: .leading, spacing: 9) {
      Txt(L("\(n) แชต", "\(n) chats"), .small, T.text2).lineLimit(1).frame(height: 22, alignment: .leading)
      HStack(spacing: 6) {
        ForEach(some) { p in
          let here = p.id == o.session.id, mood = Mood(p.session), words = p.what
          press("spot:" + p.id, "\(p.words), \(p.about)") { on in
            HStack(spacing: 6) { MenuDot(mood: mood).frame(width: 13, height: 13); Txt(words, .small.weight(.semibold), T.text).lineLimit(1).truncationMode(.middle) }.padding(.horizontal, 7)
              .frame(maxWidth: .infinity).frame(height: Hand.chip).background(T.ink(on ? 0.2 : 0.1), in: .capsule).overlay { if here { Capsule().strokeBorder(T.ink(0.65), lineWidth: 1.5) } }.contentShape(Capsule())
          }.help(p.words + "\n" + p.about)
        }
        if ids.last == "places" { press("places", L("ดูทั้งหมด", "See all of them")) { on in Txt("+\(n - some.count)", .small.weight(.semibold), T.text).padding(.horizontal, 9).frame(height: Hand.chip).background(T.ink(on ? 0.2 : 0.1), in: .capsule).contentShape(Capsule()) } }
      }
    }.padding(.horizontal, 10).padding(.top, 2)
  }
  private func row(_ r: MenuRow) -> some View {
    press(r.id, r.name) { on in
      HStack(spacing: 13) {
        Image(systemName: r.symbol).font(.system(size: 17, weight: .medium)).foregroundStyle(T.text).frame(width: Hand.sign)
        Txt(r.name, .row, T.text).lineLimit(1)
        Spacer(minLength: 8)
      }.padding(.horizontal, 10).frame(height: Hand.deed * Role.factor(reader)).background(T.ink(on ? 0.12 : 0), in: .rect(cornerRadius: 12, style: .continuous)).contentShape(Rectangle())
    }
  }
  /// anything in it that can be pressed: with a pointer, with a finger that is down already, by the keys
  private func press(_ id: String, _ words: String, @ViewBuilder _ label: @escaping (Bool) -> some View) -> some View {
    let menu = desk.menu, space = Desk.space
    return Button { desk.chooses(id) } label: { label(menu.over == id) }.buttonStyle(.plain).hand().onHover { on in if menu.stays { if on { menu.hover(id) } else if menu.over == id { menu.hover(nil) } } }
      .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(space)) } action: { menu.spots.at[id] = $0 }.accessibilityLabel(words)
  }
}

/// a face in the ring of what it does
struct MenuFace: View {
  let face: Face, mood: Mood, size: CGFloat
  var body: some View {
    let width: CGFloat = size < 30 ? 2 : 2.5, gap: CGFloat = size < 30 ? 2 : 3
    FaceView(face, size: size).padding(gap + width).overlay { if mood == .works { Comet(T.works, width: width) } else { Circle().strokeBorder(mood == .free ? T.ink(0.25) : mood.ink, lineWidth: width) } }
  }
}
/// what goes on at a place: at work it is open and turns, else it is round and full
private struct MenuDot: View {
  let mood: Mood
  var body: some View { if mood == .works { SpinArc(mood.ink, width: 2.2, part: 0.65, seconds: 1.6) } else { Circle().fill(mood == .free ? T.text3.opacity(0.8) : mood.ink).padding(1) } }
}
