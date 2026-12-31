import OracleCore
import OracleKit
import SwiftUI

/// The megaphone: one message to everybody in a team, or in all teams of a workspace. One that is held opens it, in the place of the sidebar
@MainActor @Observable final class Horn {
  /// waits: its wave has not come yet
  enum Way: Equatable { case waits, going, there, failed(String) }
  let machine: String, crew: String?
  /// who gets it
  var picked: Set<String>
  var draft = ""
  /// the words that went out last, and what became of them in each terminal
  private(set) var said: String?
  private(set) var ways: [String: Way] = [:]
  let focus = ComposerFocus()
  init(_ m: Machine, _ c: Crew?) {
    (machine, crew) = (m.id, c?.id)
    // whoever asks something takes no words now
    picked = Set((c?.sessions ?? m.sessions).filter { Mood($0) != .needs }.map(\.id))
  }
  var isGoing: Bool { ways.values.contains(.going) || isWaiting }
  var isWaiting: Bool { ways.values.contains(.waits) }

  // ── waves ──
  // Eighty who all begin to think in the same second are eighty requests on one or two accounts, and that is what a provider slows down or shuts out. So more than a handful are told
  // one wave after the other, and the next one also waits a while for those before it, when many of them are still at it.
  static let wave = 5, crowd = 10, patience: Double = 120
  /// seconds between two waves
  static let pause: Double = ProcessInfo.processInfo.environment["OC_NEXT_WAVE"].flatMap(Double.init) ?? 20
  /// so long it takes until the last one has it, about
  static func lasts(_ n: Int) -> Double { Double((n - 1) / wave) * pause }
  /// when the next one goes; nil: none waits
  private(set) var next: Date?
  /// it waits for those who are at work, longer than the pause
  private(set) var isPatient = false
  @ObservationIgnored private var hurries = false
  /// the rest at once: the person has said so
  func hurry() { hurries = true }
  /// Whoever does not have it yet does not get it
  func stop() { for (id, w) in ways where w == .waits { ways[id] = nil }; (next, isPatient) = (nil, false) }

  func send(_ desk: Desk) {
    let text = draft.trimmingCharacters(in: .whitespacesAndNewlines), to = desk.sessions(of: self).filter { picked.contains($0.id) }
    guard !text.isEmpty, !to.isEmpty, !isGoing else { return }
    // (words say that they went to many: a cat need not answer as if it were the only one)
    let words = "[to everybody in \(desk.called(self))] \(text)", reach = desk.reach
    (said, draft) = (text, "")
    ways = Dictionary(uniqueKeysWithValues: to.map { ($0.id, .waits) })
    hurries = false
    // (a handful goes at once. A second message to many stands in line behind the first)
    let isMany = to.count > Self.wave
    Task {
      while isMany, isWaiting, let o = desk.sounding, o !== self, o.isGoing { try? await Task.sleep(for: .milliseconds(300)) }
      if isMany, isWaiting { desk.sounding = self }
      var rest = to[...], told: [String] = []
      while !rest.isEmpty {
        let some = Array(rest.prefix(hurries ? rest.count : Self.wave)); rest = rest.dropFirst(some.count)
        // (somebody may have asked something meanwhile, or is gone, or the person has stopped it)
        let now = Dictionary(desk.machines.flatMap(\.sessions).map { ($0.id, $0) }) { a, _ in a }
        var go: [Session] = []
        for s in some where ways[s.id] == .waits { if let t = now[s.id], Mood(t) == .needs { ways[s.id] = .failed(L("รอคำตอบของคุณอยู่ เลยข้ามไป", "It waits for your answer, so it was left out")) } else { go.append(s) } }
        await tells(go, words, reach); told += go.map(\.id)
        guard !rest.isEmpty, isWaiting else { break }
        await rests(told, desk)
      }
      (next, isPatient) = (nil, false)
      if desk.sounding === self { desk.sounding = nil }
    }
  }
  private func tells(_ to: [Session], _ words: String, _ reach: any Reaching) async {
    for s in to { ways[s.id] = .going }
    await withTaskGroup(of: (String, Way).self) { g in
      for id in to.map(\.id) { g.addTask { do { try await reach.type(words, into: id); return (id, .there) } catch { return (id, .failed(await Say.problem(error.localizedDescription))) } } }
      for await (id, way) in g { ways[id] = way }
    }
  }
  private func rests(_ told: [String], _ desk: Desk) async {
    let from = Date.now
    next = from + Self.pause
    while isWaiting, !hurries {
      let gone = -from.timeIntervalSinceNow
      if gone >= Self.pause {
        let ids = Set(told), busy = desk.machines.flatMap(\.sessions).count { ids.contains($0.id) && Mood($0) == .works }
        if busy < Self.crowd || gone >= Self.pause + Self.patience { break }
        if !isPatient { isPatient = true }
      }
      try? await Task.sleep(for: .milliseconds(200))
    }
    isPatient = false
  }
}

extension Desk {
  func machine(of h: Horn) -> Machine? { machines.first { $0.id == h.machine } }
  func sessions(of h: Horn) -> [Session] { machine(of: h).map { m in h.crew.flatMap { c in m.crews.first { $0.id == c }?.sessions } ?? m.sessions } ?? [] }
  /// "Clowder", or one team of it
  func called(_ h: Horn) -> String { h.crew.flatMap { c in machine(of: h)?.crews.first { $0.id == c }?.session } ?? Place.name(h.machine) }
}

/// when the next wave goes, and the two things one can do about it
struct WaveLine: View {
  let h: Horn
  static func about(_ s: Double) -> String { s < 90 ? L("ราว \(Int(s)) วินาที", "about \(Int(s)) s") : L("ราว \(Int((s / 60).rounded(.up))) นาที", "about \(Int((s / 60).rounded(.up))) min") }
  var body: some View {
    HStack(spacing: 8) {
      TimelineView(.periodic(from: .now, by: 1)) { t in
        let s = Int(max(0, h.next?.timeIntervalSince(t.date) ?? 0).rounded(.up))
        Txt(h.isPatient ? L("รอให้ชุดก่อนทำเสร็จบ้าง", "Waits for some of them to finish") : h.next == nil || s == 0 ? L("กำลังส่ง", "Sending") : L("ชุดถัดไปในอีก \(s) วินาที", "The next ones in \(s) s"), .small, T.text2).monospacedDigit().lineLimit(2)
      }
      Spacer(minLength: 4)
      Button(L("หยุด", "Stop")) { h.stop() }.buttonStyle(Pill(height: 32)).fixedSize().accessibilityLabel(L("ไม่ส่งที่เหลือ", "Do not send the rest"))
      Button(L("ส่งเลย", "Send now")) { h.hurry() }.buttonStyle(Pill(height: 32)).fixedSize().accessibilityLabel(L("ส่งที่เหลือทั้งหมดเลย", "Send the rest at once"))
    }
  }
}
/// The card is closed, and some still wait for their wave: it says so on the page, and a press opens the card again
struct SoundingLine: View {
  let desk: Desk
  @Environment(\.isNarrow) private var narrow
  var body: some View {
    if let h = desk.sounding, desk.horn !== h, h.isGoing {
      let there = h.ways.values.count { $0 == .there }
      VStack(alignment: .leading, spacing: 6) {
        Button { desk.horn = h } label: { HStack(spacing: 10) { Image(systemName: "megaphone.fill").font(.system(size: 13, weight: .semibold)).foregroundStyle(T.onText).frame(width: 32, height: 32).background(T.text, in: .circle); Txt(L("บอก \(desk.called(h)) ถึงแล้ว \(there) จาก \(h.ways.count)", "Telling \(desk.called(h)): \(there) of \(h.ways.count) have it"), .row, T.text).lineLimit(1); Spacer(minLength: 0) }.contentShape(Rectangle()) }.buttonStyle(.plain).hand()
        if h.isWaiting { WaveLine(h: h) }
      }.padding(12).background(T.well, in: .rect(cornerRadius: 18, style: .continuous)).padding(.horizontal, narrow ? 12 : 24).padding(.bottom, 16)
    }
  }
}

struct HornCard: View {
  let desk: Desk, h: Horn, isBar: Bool
  var body: some View {
    @Bindable var h = h
    let all = desk.sessions(of: h), to = all.filter { h.picked.contains($0.id) }, m = desk.machine(of: h), there = h.ways.values.count { $0 == .there }, lost = h.ways.values.count { if case .failed = $0 { true } else { false } }
    VStack(spacing: 0) {
      HStack(alignment: .top, spacing: 14) {
        Image(systemName: "megaphone.fill").font(.system(size: 22, weight: .medium)).foregroundStyle(T.onText).frame(width: 54, height: 54).background(T.text, in: .circle)
        VStack(alignment: .leading, spacing: 1) {
          Txt(L("ถึงทุกตัวใน", "To everybody in"), .small, T.text2)
          HStack(spacing: 7) { Txt(desk.called(h), .title, T.text).lineLimit(1).minimumScaleFactor(0.7); if let m { Image(systemName: m.symbol).font(.system(size: 14)).foregroundStyle(T.text2) } }
        }
        Spacer(minLength: 0)
        if isBar { let left = desk.hornEdge == .left; round(left ? "sidebar.right" : "sidebar.left", left ? L("ย้ายไปด้านขวา", "Move it to the right") : L("ย้ายไปด้านซ้าย", "Move it to the left")) { desk.shift(nil) } }
        round("xmark", L("ปิด", "Close")) { desk.horn = nil }
      }.padding(.leading, 18).padding(.trailing, 14).padding(.top, 16).padding(.bottom, 12)
      HStack(spacing: 7) {
        some(L("ทุกตัว", "All"), all.filter { Mood($0) != .needs }, isAll: true); some(L("ทำงานอยู่", "At work"), all.filter { Mood($0) == .works }); some(L("ว่าง", "At rest"), all.filter { [.done, .free].contains(Mood($0)) })
        Spacer(minLength: 0)
      }.padding(.horizontal, 16).padding(.bottom, 10)
      Rectangle().fill(T.line).frame(height: 1)
      ScrollView { VStack(spacing: 0) { ForEach(all) { row($0) } }.padding(.vertical, 6).thinScrollers() }.frame(maxHeight: .infinity)
      Rectangle().fill(T.line).frame(height: 1)
      VStack(alignment: .leading, spacing: 9) {
        if let said = h.said, h.draft.isEmpty {
          HStack(alignment: .firstTextBaseline, spacing: 8) {
            if h.isGoing, !h.isWaiting { SpinArc(T.works, width: 2, part: 0.7).frame(width: 12, height: 12) } else { Image(systemName: lost == 0 ? "checkmark.circle.fill" : "exclamationmark.circle.fill").font(.system(size: 14)).foregroundStyle(lost == 0 ? T.done : T.needs) }
            Txt((lost == 0 ? L("ถึงแล้ว \(there) จาก \(h.ways.count)", "\(there) of \(h.ways.count) have it") : L("ถึงแล้ว \(there) ไม่ถึง \(lost)", "\(there) have it, \(lost) do not")) + " · " + said, .small, T.text2).lineLimit(2)
          }.padding(.horizontal, 6)
          if h.isWaiting { WaveLine(h: h).padding(.horizontal, 6) }
        } else if to.count > Horn.wave { Txt(L("ส่งทีละ \(Horn.wave) ตัว ครบใน\(WaveLine.about(Horn.lasts(to.count))) บัญชีจะได้ไม่ถูกจำกัด", "Goes to \(Horn.wave) at a time, all of them within \(WaveLine.about(Horn.lasts(to.count))), so that no account is held back"), .small, T.text2).fixedSize(horizontal: false, vertical: true).padding(.horizontal, 6) }
        field(to)
      }.padding(.horizontal, 12).padding(.vertical, 11)
    }
    .background(T.float).clipShape(.rect(cornerRadius: 34, style: .continuous)).overlay(RoundedRectangle(cornerRadius: 34, style: .continuous).strokeBorder(T.ink(0.16), lineWidth: 1)).shadow(color: .black.opacity(isBar ? 0.18 : 0.45), radius: isBar ? 14 : 36, y: isBar ? 4 : 16)
    .drawnAway(desk.hornEdge, now: { desk.hornEdge }, desk, wide: isBar ? Hand.bar : Hand.card.width, crosses: { desk.shift(nil) }) { desk.horn = nil }
    .background { if desk.seek == nil, desk.active == nil { Button("") { desk.horn = nil }.keyboardShortcut(.cancelAction).opacity(0).accessibilityHidden(true) } }
    .accessibilityElement(children: .contain).accessibilityLabel(L("โทรโข่งถึง \(desk.called(h))", "Megaphone to \(desk.called(h))"))
  }
  private func round(_ symbol: String, _ words: String, _ then: @escaping () -> Void) -> some View {
    Button(action: then) { Image(systemName: symbol).font(.system(size: 13, weight: .bold)).foregroundStyle(T.text).frame(width: Hand.level + 4, height: Hand.level + 4).background(T.ink(0.09), in: .circle).contentShape(Circle()) }.buttonStyle(.plain).hand().help(words).accessibilityLabel(words)
  }
  private func some(_ words: String, _ who: [Session], isAll: Bool = false) -> some View {
    let ids = Set(who.map(\.id)), all = Set(desk.sessions(of: h).filter { Mood($0) != .needs }.map(\.id)), on = h.picked == ids && !ids.isEmpty && (ids != all || isAll)
    // once more on the same one: nobody, to choose one by one
    return Button { h.picked = on ? [] : ids } label: { HStack(spacing: 5) { Txt(words, .small.weight(.semibold), on ? T.onText : T.text).lineLimit(1).fixedSize(); Txt("\(ids.count)", .small, on ? T.onText.opacity(0.7) : T.text2).fixedSize() }.padding(.horizontal, 11).frame(height: Hand.level).background(on ? T.text : T.ink(0.08), in: .capsule).contentShape(Capsule()) }.buttonStyle(.plain).hand().accessibilityAddTraits(on ? .isSelected : [])
  }
  private func row(_ s: Session) -> some View {
    let mood = Mood(s), on = h.picked.contains(s.id), name = desk.names[s.id] ?? s.soul, about = s.about
    return Button { if on { h.picked.remove(s.id) } else if mood != .needs { h.picked.insert(s.id) } } label: {
      HStack(spacing: 11) {
        Image(systemName: on ? "checkmark.circle.fill" : "circle").font(.system(size: 19)).foregroundStyle(on ? T.accent : T.text3)
        FaceView(desk.face(s), size: Lane.face - 4)
        VStack(alignment: .leading, spacing: 0) {
          Txt(name, .row, T.text).lineLimit(1)
          if case .failed(let why)? = h.ways[s.id] { Txt(why, .small, T.danger).lineLimit(2) } else { Txt(mood == .needs || about.isEmpty ? mood.words : about, .small, mood == .needs ? T.needsText : mood == .works ? T.worksText : T.text2).lineLimit(1) }
        }
        Spacer(minLength: 0)
        switch h.ways[s.id] {
        case .waits?: Image(systemName: "clock").font(.system(size: 13, weight: .medium)).foregroundStyle(T.text2)
        case .going?: SpinArc(T.works, width: 2, part: 0.7).frame(width: 14, height: 14)
        case .there?: Image(systemName: "checkmark").font(.system(size: 13, weight: .bold)).foregroundStyle(T.done)
        case .failed?: Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 13)).foregroundStyle(T.needs)
        case nil: Circle().fill(mood.ink).frame(width: 8, height: 8)
        }
      }.padding(.horizontal, 18).frame(minHeight: Hand.tile - 6).opacity(on || h.ways[s.id] != nil ? 1 : 0.55).contentShape(Rectangle())
    }.buttonStyle(.plain).hand().accessibilityLabel([name, mood.words, about].filter { !$0.isEmpty }.joined(separator: ", ")).accessibilityAddTraits(on ? .isSelected : [])
  }
  private func field(_ to: [Session]) -> some View {
    @Bindable var h = h
    let size = Role.chat.size, line = ComposerField.line(size), off = h.draft.allSatisfy(\.isWhitespace) || to.isEmpty || h.isGoing, tall: CGFloat = 44
    var keys: ComposerKeys { var k = ComposerKeys { h.send(desk) }; k.escape = { desk.horn = nil; return true }; return k }
    return HStack(alignment: .bottom, spacing: 8) {
      HStack(alignment: .bottom, spacing: 6) {
        ComposerField(text: $h.draft, focus: h.focus, placeholder: L("บอกทุกตัว", "Say it to all"), size: size, color: T.text, hint: T.text3, maxHeight: line * 6, keys: keys, onFiles: { _ in }).padding(.vertical, (tall - line) / 2)
        Button { h.send(desk) } label: { HStack(spacing: 5) { Image(systemName: "megaphone.fill").font(.system(size: 12, weight: .bold)); Text("\(to.count)").font(.system(size: 14, weight: .bold)).monospacedDigit() }.foregroundStyle(off ? T.text3 : T.onText).padding(.horizontal, 12).frame(height: 34).background(off ? T.ink(0.1) : T.text, in: .capsule).contentShape(Capsule()) }
          .buttonStyle(.plain).hand(!off).disabled(off).padding(.bottom, 5).accessibilityLabel(L("ส่งถึง \(to.count) ตัว", "Send to \(to.count)"))
      }.padding(.leading, 15).padding(.trailing, 5).frame(minHeight: tall).background(T.ink(0.06), in: .rect(cornerRadius: tall / 2, style: .continuous)).overlay(RoundedRectangle(cornerRadius: tall / 2, style: .continuous).strokeBorder(T.ink(0.14), lineWidth: 1))
    }
  }
}
