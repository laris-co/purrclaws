import OracleCore
import OracleKit
import SwiftUI

// Which model answers. A small mark in the head of a chat says it. A press on it opens this card over the field: every model the server offers for this cat, the one that answers now marked, and one press on another. It answers from the
// next message on, in all chats with this cat. (After Oracle Desk's card for tokens. What there is, and which one it is, the server says: GET /api/model-choice)

@MainActor @Observable final class Models {
  static let shared = Models()
  /// by the id of a chat
  private(set) var books: [String: WireChoice] = [:]
  private(set) var trouble: [String: String] = [:]
  /// which one is on its way to be the one, by the id of a chat ("": what it is by itself)
  private(set) var going: [String: String] = [:]
  /// A person who is no admin may not choose, and an older server knows nothing of it: then nothing here is shown at all
  private(set) var may = true

  func look(_ s: Session, _ reach: PurrReach) async {
    guard may, s.space != Place.rooms else { return }
    do { books[s.id] = try await reach.model(s.id); trouble[s.id] = nil } catch let e as PurrError where [401, 403, 404, 501].contains(e.status) { if e.status != 404 || books.isEmpty { may = false } } catch { trouble[s.id] = Say.problem(error.localizedDescription) }
  }
  /// true: it answers from now on
  func choose(_ model: String?, _ s: Session, _ reach: PurrReach) async -> Bool {
    guard going[s.id] == nil else { return false }
    (going[s.id], trouble[s.id]) = (model ?? "", nil)
    defer { going[s.id] = nil }
    // (it counts for all chats with this cat: what was read of the others is not true any more)
    do { books = [s.id: try await reach.choose(model: model, for: s.id)]; return true } catch { trouble[s.id] = Say.problem(error.localizedDescription); return false }
  }
}

/// the mark in the head: the model by its name, and the way to the card
struct ModelMark: View {
  let desk: Desk, w: Watch, s: Session
  var body: some View {
    ZStack {
      if let b = Models.shared.books[s.id], let now = b.current {
        Button { withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.18)) { w.wantsModel.toggle() } } label: {
          HStack(spacing: 5) {
            Image(systemName: "cpu").font(.system(size: 11, weight: .semibold)); Txt(now.name, .small.weight(.semibold), T.text).lineLimit(1).truncationMode(.middle).frame(maxWidth: 150)
            Image(systemName: "chevron.down").font(.system(size: 8, weight: .bold)).foregroundStyle(T.text2).rotationEffect(.degrees(w.wantsModel ? 180 : 0))
          }.foregroundStyle(T.text).padding(.horizontal, 9).frame(height: Hand.tiny).background(T.float.opacity(0.6), in: .capsule).background(T.ink(0.1), in: .capsule).overlay(Capsule().strokeBorder(T.ink(0.14), lineWidth: 1)).fixedSize().contentShape(Rectangle().inset(by: -9))
        }.buttonStyle(.plain).hand().accessibilityLabel(L("ตอบด้วย \(now.name) แตะเพื่อเปลี่ยนโมเดล", "Answers with \(now.name). Tap to change the model"))
      }
    }.task(id: s.id) { await Models.shared.look(s, desk.reach) }
  }
}

struct ModelCard: View {
  let desk: Desk, w: Watch, s: Session, name: String
  @State private var all = false
  private var it: Models { Models.shared }
  static let few = 5
  var body: some View {
    let book = it.books[s.id], going = it.going[s.id]
    VStack(alignment: .leading, spacing: 12) {
      HStack(alignment: .firstTextBaseline, spacing: 9) {
        Image(systemName: "cpu").font(.system(size: 14, weight: .semibold)).foregroundStyle(T.text2)
        VStack(alignment: .leading, spacing: 1) {
          Txt(book?.current.map { L("ตอบด้วย \($0.name)", "Answers with \($0.name)") } ?? L("โมเดล", "Model"), .row.weight(.semibold), T.text).fixedSize(horizontal: false, vertical: true)
          Txt(L("เลือกแล้วใช้กับทุกแชตของ \(name) ตั้งแต่ข้อความหน้า", "Counts for all chats with \(name), from the next message on"), .small, T.text2).fixedSize(horizontal: false, vertical: true)
        }
        Spacer(minLength: 0)
        Button { shut() } label: { Image(systemName: "xmark").font(.system(size: 11, weight: .bold)).foregroundStyle(T.text2).frame(width: 30, height: 30).contentShape(Rectangle().inset(by: -7)) }.buttonStyle(.plain).hand().accessibilityLabel(L("ปิด", "Close"))
      }
      if let book {
        let rows = book.ordered, some = all ? rows : Array(rows.prefix(Self.few)), rest = rows.count - some.count
        ScrollView { VStack(spacing: 6) { ForEach(some) { row($0, book, going) } } }.scrollBounceBehavior(.basedOnSize).frame(maxHeight: all ? 330 : CGFloat(some.count) * 48 - 6).fixedSize(horizontal: false, vertical: !all)
        FlowRow(spacing: 8) {
          if rest > 0 { Button(L("อีก \(rest) โมเดล", "\(rest) more")) { withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.18)) { all = true } }.buttonStyle(Pill(kind: .quiet, height: 32)) }
          if book.isChosen { Button(L("ใช้ค่าเริ่มต้น", "As it was by itself")) { go(nil, book) }.buttonStyle(Pill(kind: .quiet, height: 32)).disabled(going != nil) }
        }
      } else if it.trouble[s.id] == nil { HStack(spacing: 10) { SpinArc(T.text2, width: 2, part: 0.7).frame(width: 14, height: 14); Txt(L("กำลังดูว่ามีโมเดลอะไรบ้าง…", "Looking which models there are …"), .small, T.text2) } }
      if let t = it.trouble[s.id] {
        Txt(t, .small, T.danger).fixedSize(horizontal: false, vertical: true)
        if book == nil { Button(L("ลองใหม่", "Try again")) { Task { await it.look(s, desk.reach) } }.buttonStyle(Pill(height: 32)) }
      }
    }.padding(16).frame(maxWidth: .infinity, alignment: .leading).background(T.ink(0.06), in: .rect(cornerRadius: 20, style: .continuous))
      .task(id: s.id) { await it.look(s, desk.reach) }.accessibilityElement(children: .contain).accessibilityLabel(L("เลือกโมเดลของ \(name)", "Choose the model of \(name)"))
  }
  private func row(_ m: WireChoice.Row, _ b: WireChoice, _ going: String?) -> some View {
    let isOn = m.value == b.now
    return Button { if isOn { shut() } else { go(m.value, b) } } label: {
      HStack(spacing: 11) {
        ZStack { if going == m.value { SpinArc(T.text2, width: 2, part: 0.7).frame(width: 15, height: 15) } else { Image(systemName: isOn ? "largecircle.fill.circle" : "circle").font(.system(size: 17)).foregroundStyle(isOn ? T.text : T.text3) } }.frame(width: 18)
        Txt(m.name, .row, T.text).lineLimit(1).truncationMode(.middle).layoutPriority(1)
        Spacer(minLength: 6)
        // (where there is little room the name of the model is what counts)
        HStack(spacing: 0) { Txt(m.service, .small, T.text2).lineLimit(1); if let z = m.size { Txt(" · " + z, .small, T.text2).monospacedDigit().lineLimit(1).fixedSize() } }
      }.padding(.horizontal, 12).frame(minHeight: 42).background(T.ink(isOn ? 0.12 : 0.05), in: .rect(cornerRadius: 13, style: .continuous)).contentShape(Rectangle())
    }.buttonStyle(.plain).hand().disabled(going != nil).accessibilityAddTraits(isOn ? .isSelected : [])
  }
  private func shut() { withAnimation(Motion.isLess ? nil : .easeOut(duration: 0.18)) { w.wantsModel = false } }
  private func go(_ to: String?, _ b: WireChoice) { Task { if await desk.answers(with: to, s) { shut() } } }
}

extension Desk {
  /// Another model for this cat (nil: what it would be by itself), and for a while the way back. True: the server has it
  func answers(with model: String?, _ s: Session) async -> Bool {
    let it = Models.shared, was = it.books[s.id], had = was?.isChosen == true ? was?.now : nil, reach = reach
    guard await it.choose(model, s, reach) else { return false }
    let now = it.books[s.id]?.current?.name ?? ""
    told = Told(face: face(s), who: names[s.id] ?? s.soul, what: L("ตอบด้วย \(now) ตั้งแต่ข้อความหน้า", "answers with \(now) from the next message on")) { Task { _ = await it.choose(had, s, reach) } }
    return true
  }
}
