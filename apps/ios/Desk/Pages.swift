import OracleCore
import OracleKit
import SwiftUI

// The pages, and the bar that leads to them: who is in each team, every chat by the clock, and what there is to do. A press on a page is all there is to it: nothing in the bar moves, and nothing
// comes into it by itself.

enum Level: String, CaseIterable {
  case teams, chats, tasks
  @MainActor var words: String { switch self { case .teams: L("ทีม", "Teams"); case .chats: L("แชต", "Chats"); case .tasks: L("งาน", "Tasks") } }
  var symbol: String { switch self { case .teams: "person.2.fill"; case .chats: "bubble.left.and.bubble.right.fill"; case .tasks: "checklist" } }
  private var colour: RGB { switch self { case .teams: RGB("#8A4F9D"); case .chats: RGB("#2F7F8E"); case .tasks: RGB("#3F8F6B") } }
  /// white signs stand on it (3 to 1), and white words (4.5 to 1)
  var fill: Color { colour.holdingWhite(3).color }
  var underWords: Color { colour.holdingWhite(4.5).color }
  /// ⌘1 to ⌘3
  var key: String { "\(1 + (Level.allCases.firstIndex(of: self) ?? 0))" }
}

/// what the bar has room for in a window of this width
struct BarPlan: Equatable {
  /// the names stand beside the signs. isBelow: it has a line of its own, and fills it
  var hasWords = false, isBelow = false
  /// what is left for the moods beside it: they need two lines in it, at most
  var beside: CGFloat = 0
  static let icon: CGFloat = 48, gap: CGFloat = 2
  static func side(_ narrow: Bool) -> CGFloat { narrow ? 24 : 40 }
  @MainActor static func words(_ s: String) -> CGFloat { 6 + Ruler.width(s, Role.small.size, .medium) }
  @MainActor static func number(_ n: Int) -> CGFloat { n > 0 ? 6 + Ruler.width("\(n)", Role.small.size, .bold) : 0 }
  /// the narrowest place in which they stand in two lines
  static func half(_ all: [CGFloat], _ gap: CGFloat) -> CGFloat {
    func line(_ some: ArraySlice<CGFloat>) -> CGFloat { some.reduce(0, +) + gap * CGFloat(max(0, some.count - 1)) }
    return all.indices.map { k in max(line(all[...k]), line(all[(k + 1)...])) }.min() ?? 0
  }
  @MainActor init(tasks: Int, moods: [CGFloat], width: CGFloat) {
    let narrow = width < 600, inside = min(1100, width) - 2 * Self.side(narrow), room = inside - Self.half(moods, MoodLine.gap(narrow)) - 12
    let n = CGFloat(Level.allCases.count), bare = 4 + n * Self.icon + (n - 1) * Self.gap + Self.number(tasks), whole = bare + Level.allCases.map { Self.words($0.words) }.reduce(0, +)
    isBelow = narrow || bare > room
    hasWords = whole <= (isBelow ? inside : room)
    beside = isBelow ? inside : inside - (hasWords ? whole : bare) - 12
  }
}

struct PageSwitch: View {
  let desk: Desk, plan: BarPlan
  @Namespace private var space
  var body: some View {
    HStack(spacing: BarPlan.gap) { ForEach(Level.allCases, id: \.self) { one($0, $0 == .tasks ? desk.openJobs.count : 0) } }
      .padding(2).background(T.ink(0.07), in: .capsule).fixedSize(horizontal: !plan.isBelow, vertical: true).moves(.easeOut(duration: 0.18), desk.page)
  }
  private func one(_ l: Level, _ n: Int) -> some View {
    let on = desk.page == l, ink: Color = on ? .white : T.text2, wide = BarPlan.icon + BarPlan.number(n) + (plan.hasWords ? BarPlan.words(l.words) : 0)
    return Hover { over in
      Button { desk.show(l) } label: {
        HStack(spacing: 6) {
          Image(systemName: l.symbol).font(.system(size: 15, weight: .medium)).frame(width: 21)
          if plan.hasWords { Text(l.words).font(.system(size: Role.small.size, weight: .medium)).lineLimit(1).fixedSize() }
          if n > 0 { Text("\(n)").font(.system(size: Role.small.size, weight: .bold)).monospacedDigit().foregroundStyle(on ? ink : T.text).fixedSize() }
        }.foregroundStyle(ink).frame(width: plan.isBelow ? nil : wide).frame(minWidth: plan.isBelow ? wide : nil, maxWidth: plan.isBelow ? .infinity : nil).frame(height: Hand.level).contentShape(Rectangle().inset(by: -5))
      }.buttonStyle(.plain)
        // (under the one that is open: it moves from one sign to the other)
        .background { if on { Capsule().fill(plan.hasWords ? l.underWords : l.fill).matchedGeometryEffect(id: "open", in: space) } else if over { Capsule().fill(T.ink(0.07)) } }
        .hand().help("\(l.words) · ⌘\(l.key)").accessibilityLabel(n > 0 ? "\(l.words), \(n)" : l.words).accessibilityAddTraits(on ? .isSelected : [])
    }
  }
}

/// for the menu bar of an iPad
struct PageKeys: View {
  let desk: Desk
  var body: some View { ForEach(Level.allCases, id: \.self) { l in Button(l.words) { desk.show(l) }.keyboardShortcut(KeyEquivalent(Character(l.key))) } }
}

/// How many work, are through, are free, and wait: the same line on every page, beside the bar
struct MoodLine: View {
  let all: [Session]
  @Environment(\.isNarrow) private var narrow
  static func gap(_ narrow: Bool) -> CGFloat { narrow ? 18 : 20 }
  private static let order = [Mood.works, .done, .free, .needs]
  /// how wide each of them is, for the bar
  static func widths(_ all: [Session], _ reader: DynamicTypeSize) -> [CGFloat] {
    let r = Role.body.scaled(reader)
    return order.map { m in 21 + Ruler.width("\(all.count(m))", r.size, .semibold) + Ruler.width(m.words, r.size, m == .needs ? .semibold : .regular) }
  }
  var body: some View {
    FlowRow(spacing: Self.gap(narrow), line: 6) {
      ForEach(Self.order, id: \.self) { m in
        let n = all.count(m), presses = m == .needs && n > 0
        HStack(spacing: 8) {
          RoundedRectangle(cornerRadius: 3).fill(m.ink).frame(width: 8, height: 16)
          HStack(spacing: 5) { Txt("\(n)", .body.weight(.semibold), presses ? T.needsText : T.text); Txt(m.words, .body.weight(presses ? .semibold : .regular), presses ? T.needsText : T.text2) }
        }.fixedSize().accessibilityElement(children: .combine)
      }
    }
  }
}

/// For the left thumb, at the foot of every page: it says where one is, and a press goes on to the next. Beside it, something to do for a cat
struct Foot: View {
  let desk: Desk
  @Environment(\.isNarrow) private var narrow
  var body: some View {
    GeometryReader { g in
      let ground = desk.ground(g.size.width), isHere = desk.opener == nil && !desk.isCarrying && desk.crossing == nil && ground.hasFoot, side: CGFloat = narrow ? 12 : 20
      ZStack(alignment: .bottomLeading) {
        Color.clear.allowsHitTesting(false)
        if desk.giving.isOpen {
          Veil { desk.giving.isOpen = false }
          GiveField(desk: desk, soul: nil).background(T.float, in: .rect(cornerRadius: 22, style: .continuous)).shadow(color: .black.opacity(0.35), radius: 24, y: 8)
            .frame(maxWidth: 640).padding(side).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom).transition(.scale(scale: 0.96, anchor: .bottom).combined(with: .opacity))
        } else if isHere {
          // (over a face that stands at that corner)
          HStack(spacing: 12) { turner; if desk.page != .tasks, !desk.cats.isEmpty { give } }.padding(side).padding(.bottom, desk.thumbLift).transition(.opacity)
        }
      }.padding(.leading, ground.left).padding(.trailing, ground.right).moves(.spring(duration: 0.3, bounce: 0.12), "\(isHere) \(desk.giving.isOpen) \(ground) \(desk.thumbLift)")
    }.ignoresSafeArea(desk.giving.isOpen ? [] : .keyboard)
  }
  private var turner: some View {
    let l = desk.page, next = desk.nextPage
    return Button { desk.walk() } label: {
      HStack(spacing: 11) {
        Image(systemName: l.symbol).font(.system(size: 13, weight: .semibold)).foregroundStyle(.white).frame(width: 28, height: 28).background(l.fill, in: .rect(cornerRadius: 7.5, style: .continuous))
        // (as wide as the longest of them: what is pressed again and again stays under the finger, and so does what stands beside it)
        if !narrow { ZStack(alignment: .leading) { ForEach(Level.allCases, id: \.self) { Text($0.words).hidden() }; Text(l.words) }.font(.system(size: 15, weight: .semibold)).lineLimit(1).fixedSize() }
        Image(systemName: "chevron.right").font(.system(size: 11, weight: .bold)).foregroundStyle(T.text2)
      }.foregroundStyle(T.text).padding(.leading, 12).padding(.trailing, 16).frame(height: 48).background(T.bar, in: .capsule).overlay(Capsule().strokeBorder(T.ink(0.16), lineWidth: 1)).shadow(color: .black.opacity(0.28), radius: 12, y: 4).contentShape(Capsule())
    }.buttonStyle(.plain).hand().accessibilityLabel(L("ตอนนี้ดู\(l.words) กดเพื่อไป\(next.words)", "Shows \(l.words). Press for \(next.words)"))
  }
  private var give: some View {
    Button { desk.giving.isOpen = true } label: {
      HStack(spacing: 8) { Image(systemName: "plus").font(.system(size: 17, weight: .bold)); Text(L("งาน", "Task")).font(.system(size: 16, weight: .semibold)) }
        .foregroundStyle(T.onText).padding(.leading, 18).padding(.trailing, 22).frame(height: 48).background(T.text, in: .capsule).shadow(color: .black.opacity(0.3), radius: 14, y: 5).contentShape(Capsule())
    }.buttonStyle(.plain).hand().keyboardShortcut("n", modifiers: [.command, .shift]).accessibilityLabel(L("ให้งานแหมว", "Give a cat a task"))
  }
}
extension Desk {
  /// over a face that stands at that corner
  var thumbLift: CGFloat { faces.contains { $0.side == .left && $0.high > 0.8 } ? Hand.bubble + 20 : 0 }
}

/// over the page while something else comes before it: a press there puts that away
struct Veil: View {
  let away: () -> Void
  var body: some View { Button(action: away) { T.dim.contentShape(Rectangle()) }.buttonStyle(.plain).ignoresSafeArea().accessibilityLabel(L("ปิด", "Close")) }
}
