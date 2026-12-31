import OracleCore
import OracleKit
import SwiftUI

// What there is to do. A task is for one cat. It waits until somebody lets the cat do it, runs in a chat of its own, and keeps what came out. The page has all of them, the card of a cat its own.

/// what is being written down for a cat
@MainActor @Observable final class Giving {
  var words = ""
  /// for whom, by the id of the soul; nil: the lead of the first team
  var to: String?
  /// the field lies over the page: the button beside the left thumb, or the menu of a cat
  var isOpen = false
  private(set) var isBusy = false
  private(set) var problem: String?
  /// runs: it begins at once
  func give(_ desk: Desk, to soul: String, runs: Bool) {
    let all = words.trimmingCharacters(in: .whitespacesAndNewlines), first = all.split(separator: "\n", maxSplits: 1, omittingEmptySubsequences: true).map(String.init)
    guard !isBusy, let title = first.first, let reach = desk.reach as? PurrReach else { return }
    (isBusy, problem) = (true, nil)
    Task {
      do {
        try await reach.give(title, first.count > 1 ? first[1] : "", to: soul, runs: runs)
        (words, isOpen) = ("", false)
      } catch { problem = Say.problem(error.localizedDescription) }
      isBusy = false
    }
  }
}

extension Desk {
  var openJobs: [Job] { reach.board.jobs.filter { $0.state == .todo || $0.state == .doing } }
  func jobs(of soul: String) -> [Job] { reach.board.jobs.filter { $0.bot == soul } }
  /// the cat of a task, as it stands in the list
  func cat(of j: Job) -> Session? { cats.first { soul($0) == j.bot } }
  /// for whom the next one is: the lead, until the person picks another
  var givesTo: Session? { let all = cats; return giving.to.flatMap { k in all.first { soul($0) == k } } ?? all.first(where: \.isLead) ?? all.first }
  func runs(_ j: Job) { act(j) { try await $0.runTask(j.id) } }
  func stops(_ j: Job) { if let s = j.session { act(j) { try await $0.interrupt(s) } } }
  private func act(_ j: Job, _ it: @escaping (PurrReach) async throws -> Void) {
    Task { do { try await it(reach) } catch { told = Told(face: cat(of: j).map(face) ?? Face(emoji: "", color: "#777777"), who: j.title, what: Say.problem(error.localizedDescription), undo: nil) } }
  }
}

/// all of them, by what is to be done with them
struct JobsPage: View {
  let desk: Desk
  @Environment(\.isNarrow) private var narrow
  @State private var most = 12
  var body: some View {
    let all = desk.reach.board.jobs, done = all.filter { $0.state == .done }
    VStack(alignment: .leading, spacing: 26) {
      GiveField(desk: desk, soul: nil)
      if all.isEmpty { Txt(L("ยังไม่มีงาน เขียนไว้ด้านบน เลือกแหมว แล้วให้ทำเลยก็ได้ จดไว้ก่อนก็ได้", "No task yet. Write one above, choose a cat, and let it begin now or later"), .body, T.text2).padding(.horizontal, 8) }
      part(L("กำลังทำ", "At work"), all.filter { $0.state == .doing }, Mood.works.ink)
      part(L("รอเริ่ม", "Waiting to begin"), all.filter { $0.state == .todo }, T.free)
      part(L("ทำไม่สำเร็จ", "Did not work out"), all.filter { $0.state == .failed }, T.danger)
      VStack(alignment: .leading, spacing: 12) {
        part(L("เสร็จแล้ว", "Done"), Array(done.prefix(most)), T.done, of: done.count)
        if done.count > most { Button(L("ดูอีก \(done.count - most)", "Show \(done.count - most) more")) { most = done.count }.buttonStyle(Pill(height: Hand.level + 6)) }
      }
    }.padding(.horizontal, narrow ? 8 : 16).padding(.top, 14)
  }
  @ViewBuilder private func part(_ title: String, _ some: [Job], _ ink: Color, of n: Int? = nil) -> some View {
    if !some.isEmpty {
      VStack(alignment: .leading, spacing: 10) {
        HStack(spacing: 8) { RoundedRectangle(cornerRadius: 3).fill(ink).frame(width: 8, height: 16); Txt(title, .team, T.text); Txt("\(n ?? some.count)", .team.weight(.regular), T.text2).monospacedDigit() }.padding(.horizontal, 8)
        VStack(spacing: 8) { ForEach(some) { JobRow(desk: desk, j: $0, tellsWho: true) } }
      }
    }
  }
}

/// the tasks of one cat, in its card
struct JobsOfOne: View {
  let desk: Desk, s: Session
  var body: some View {
    let all = desk.jobs(of: desk.soul(s))
    ScrollView {
      VStack(alignment: .leading, spacing: 10) {
        GiveField(desk: desk, soul: desk.soul(s)).padding(.bottom, 8)
        if all.isEmpty { Txt(L("\(desk.names[s.id] ?? "") ยังไม่มีงาน", "\(desk.names[s.id] ?? "") has no task yet"), .body, T.text2).padding(.horizontal, 8) }
        ForEach(all) { JobRow(desk: desk, j: $0, tellsWho: false) }
      }.padding(16)
    }.frame(maxHeight: .infinity)
  }
}

/// One task. A press unfolds it: what was asked for, and what came out
private struct JobRow: View {
  let desk: Desk, j: Job, tellsWho: Bool
  @State private var isOpen = false
  var body: some View {
    let cat = desk.cat(of: j)
    VStack(alignment: .leading, spacing: 12) {
      HStack(alignment: .center, spacing: 12) {
        Button { withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.2)) { isOpen.toggle() } } label: {
          HStack(spacing: 12) {
            if tellsWho, let cat { FaceView(desk.face(cat), size: Lane.face).overlay { if j.state == .doing { SpinArc(T.works, width: 2, part: 0.35, seconds: 1.6).padding(-4) } } } else { sign }
            VStack(alignment: .leading, spacing: 1) {
              Txt(j.title, .row, T.text).lineLimit(isOpen ? nil : 1)
              if !isOpen, let r = said { Txt(r, .small, j.state == .failed ? T.danger : T.text2).lineLimit(1) }
            }
            Spacer(minLength: 8)
            Txt(when, .small, T.text3).monospacedDigit().lineLimit(1).fixedSize()
          }.contentShape(Rectangle())
        }.buttonStyle(.plain).hand().accessibilityValue(isOpen ? L("กางอยู่", "unfolded") : "")
        switch j.state {
        case .todo: Button(L("ให้ทำเลย", "Begin")) { desk.runs(j) }.buttonStyle(Pill(kind: .primary, height: 36))
        case .failed: Button(L("ลองอีกครั้ง", "Try again")) { desk.runs(j) }.buttonStyle(Pill(height: 36))
        case .doing: if j.canStop { Button(L("หยุด", "Stop")) { desk.stops(j) }.buttonStyle(Pill(height: 36)) }
        case .done: EmptyView()
        }
      }.frame(minHeight: Hand.tile)
      if isOpen {
        VStack(alignment: .leading, spacing: 12) {
          if !j.detail.isEmpty { Txt(j.detail, .body, T.text2).fixedSize(horizontal: false, vertical: true).textSelection(.enabled) }
          if let r = j.result, !r.isEmpty { if j.state == .failed { Txt(r, .body, T.danger).fixedSize(horizontal: false, vertical: true) } else { MarkdownView(r, style: T.markdown).frame(maxWidth: .infinity, alignment: .leading) } }
          if let s = j.session, desk.reach.board.body("s:" + s) != nil { Button(L("เปิดแชตของงานนี้", "Open its chat")) { desk.shows("s:" + s) }.buttonStyle(Pill(height: 34)) }
        }.padding(.bottom, 14).frame(maxWidth: .infinity, alignment: .leading)
      }
    }.padding(.horizontal, 14).background(T.card, in: .rect(cornerRadius: 16, style: .continuous))
  }
  @ViewBuilder private var sign: some View {
    ZStack {
      switch j.state {
      case .doing: SpinArc(T.works, width: 2.5, part: 0.65).frame(width: 20, height: 20)
      case .todo: Circle().strokeBorder(T.text3, lineWidth: 2).frame(width: 20, height: 20)
      case .done: Image(systemName: "checkmark.circle.fill").font(.system(size: 20)).foregroundStyle(T.done)
      case .failed: Image(systemName: "xmark.circle.fill").font(.system(size: 20)).foregroundStyle(T.danger)
      }
    }.frame(width: 28)
  }
  private var said: String? { (j.result.map { Transcript.oneLine(Transcript.plain($0), 160) } ?? j.detail).nonEmpty }
  private var when: String { Desk.ago((j.ended ?? j.created).timeIntervalSince1970 * 1000) }
}
private extension String { var nonEmpty: String? { isEmpty ? nil : self } }

/// Something to do is written here. soul: it is for this one, and nobody else is to be chosen
struct GiveField: View {
  let desk: Desk, soul: String?
  @Environment(\.isNarrow) private var narrow
  @FocusState private var on: Bool
  var body: some View {
    @Bindable var g = desk.giving
    let to = soul ?? desk.givesTo.map(desk.soul), isEmpty = g.words.allSatisfy(\.isWhitespace), name = desk.cats.first { desk.soul($0) == to }.flatMap { desk.names[$0.id] } ?? ""
    VStack(alignment: .leading, spacing: 12) {
      TextField(L("มีอะไรให้ทำ", "What is there to do?"), text: $g.words, prompt: Text(L("มีอะไรให้ทำ บรรทัดแรกเป็นชื่องาน", "What is there to do? The first line is its name")).foregroundStyle(T.text2), axis: .vertical)
        .textFieldStyle(.plain).font(Role.chat.font).foregroundStyle(T.text).lineLimit(1...8).focused($on)
      if let p = g.problem { Txt(p, .small, T.danger).fixedSize(horizontal: false, vertical: true) }
      if narrow, soul == nil { cats(to) }
      HStack(spacing: 8) {
        if !narrow, soul == nil { cats(to) }
        Spacer(minLength: 0)
        if g.isBusy { SpinArc(T.works, width: 2, part: 0.6).frame(width: 18, height: 18) }
        Button(L("จดไว้", "Keep")) { if let to { on = false; g.give(desk, to: to, runs: false) } }.buttonStyle(Pill(height: 40)).disabled(isEmpty || g.isBusy || to == nil)
        Button(L("ให้ \(name) ทำเลย", "Let \(name) begin")) { if let to { on = false; g.give(desk, to: to, runs: true) } }.buttonStyle(Pill(kind: .primary, height: 40)).keyboardShortcut(.return, modifiers: .command).disabled(isEmpty || g.isBusy || to == nil)
      }
    }.padding(16).background(T.ink(0.05), in: .rect(cornerRadius: 22, style: .continuous)).overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).strokeBorder(T.ink(on ? 0.35 : 0.14), lineWidth: 1)).contentShape(Rectangle()).onTapGesture { on = true }
      .task { if desk.giving.isOpen { on = true } }
  }
  /// everybody it can be for, the lead first
  private func cats(_ to: String?) -> some View {
    ScrollView(.horizontal) { HStack(spacing: 6) { ForEach(desk.cats.sorted { ($0.isLead ? 0 : 1, desk.names[$0.id] ?? "") < ($1.isLead ? 0 : 1, desk.names[$1.id] ?? "") }) { one($0, desk.soul($0) == to) } } }.scrollIndicators(.hidden).scrollBounceBehavior(.basedOnSize, axes: .horizontal)
  }
  private func one(_ s: Session, _ isOn: Bool) -> some View {
    Button { desk.giving.to = desk.soul(s) } label: {
      HStack(spacing: 7) { FaceView(desk.face(s), size: 26); if isOn { Txt(desk.names[s.id] ?? s.soul, .small.weight(.semibold), T.text).fixedSize() } }
        .padding(.leading, 5).padding(.trailing, isOn ? 12 : 5).frame(height: 38).background(T.ink(isOn ? 0.12 : 0), in: .capsule).overlay(Capsule().strokeBorder(T.ink(isOn ? 0.3 : 0), lineWidth: 1)).contentShape(Capsule())
    }.buttonStyle(.plain).hand().accessibilityLabel(desk.names[s.id] ?? s.soul).accessibilityAddTraits(isOn ? .isSelected : [])
  }
}
