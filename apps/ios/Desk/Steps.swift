import OracleCore
import OracleKit
import SwiftUI

// What a run for a picture or a check may ask of this page (`--do "settled;watch=Siam;reply=hello;until=still"`): the same as a finger would do.

extension Desk {
  /// a cat by its name, or a chat by its id
  private func who(_ v: String) -> Session? { reach.board.body("s:" + v) ?? cats.first { (names[$0.id] ?? "").caseInsensitiveCompare(v) == .orderedSame } }
  private func wait(_ most: Double = 120, _ until: () -> Bool) async -> Bool {
    let end = Date.now + most
    while !until() { if Date.now > end { return false }; try? await Task.sleep(for: .milliseconds(100)) }
    return true
  }
  func step(_ name: String, _ v: String) async -> Bool {
    switch name {
    // the server has told who there is
    case "settled": _ = await wait(20) { !reach.board.spaces.isEmpty }; try? await Task.sleep(for: .milliseconds(700))
    case "watch", "beside": if let s = who(v) { look(s, beside: name == "beside") } else { print("STAGE nobody is \(v)") }
    case "fresh": if let s = who(v) { begins(with: s); _ = await wait(5) { corner.session?.isNew == true } }
    case "write": corner.draft = v
    case "reply": corner.draft = v; corner.send(reach)
    // a file of this computer (a simulator reads those), as if it had been picked
    case "attach": corner.attach([URL(fileURLWithPath: v)], reach); print("STAGE attach", await wait(30) { corner.bags.allSatisfy { $0.isUp || $0.trouble != nil } }, corner.bags.map { $0.name + ($0.trouble.map { " TROUBLE " + $0 } ?? "") })
    case "works": print("STAGE works", await wait { corner.session.map(Mood.init) == .works })
    case "asks": print("STAGE asks", await wait { corner.asks != nil }, corner.asks?.card?.tool ?? "")
    case "still": try? await Task.sleep(for: .milliseconds(600)); print("STAGE still", await wait(240) { !corner.isSending && corner.session.map(Mood.init).map { $0 != .works && $0 != .needs } == true }); try? await Task.sleep(for: .milliseconds(900))
    case "answer": try? await Task.sleep(for: .milliseconds(800)); corner.answer(Int(v) ?? 1, nil, reach)
    case "refuse": try? await Task.sleep(for: .milliseconds(800)); corner.draft = v; corner.send(reach)
    case "halt": corner.stops(reach)
    case "talk": VoiceDoor.shared.open(corner, reach)
    case "todo": corner.isJobs = v != "off"
    case "goto": if let l = Level(rawValue: v) { show(l) }
    case "give": giving.words = v
    case "for": giving.to = who(v).map(soul)
    case "begin", "keep": if let k = givesTo.map(soul) { giving.give(self, to: k, runs: name == "begin") }
    case "idea": giving.isOpen = v != "off"
    case "seek": seeks(v)
    case "new": start()
    case "leave": leave()
    case "fold": fold(corner)
    case "full": fills(corner)
    case "pin": if let s = who(v) { pin(s, true) }
    case "hold": if let s = who(v) { openMenu(s, from: .face, box: CGRect(x: 330, y: 360, width: Hand.orbit, height: 170), at: CGPoint(x: 390, y: 430), look: .ring); _ = menu.lift() }
    case "list": if let s = who(v) { openMenu(s, from: .row, box: CGRect(x: 60, y: 700, width: 300, height: 60), at: CGPoint(x: 160, y: 730)); _ = menu.lift() }
    // =open, or a part of a model's name: the card opens, and that one is chosen
    case "model":
      guard let s = corner.session else { return true }
      _ = await wait(20) { Models.shared.books[s.id] != nil }
      corner.wantsModel = true
      if v != "open", let m = Models.shared.books[s.id]?.rows.first(where: { $0.value.contains(v) }) { print("STAGE model", await answers(with: m.value, s), Models.shared.books[s.id]?.now ?? ""); corner.wantsModel = false }
    case "horn": if let m = workspaces.first { call(m) }
    // to everybody in the megaphone, and to both who stand side by side
    case "call": if let h = horn { h.draft = v; h.send(self); print("STAGE call", await wait(60) { !h.isGoing }, h.ways.values.filter { $0 == .there }.count, "of", h.picked.count) }
    case "both": both.draft = v; print("STAGE both", hasBoth, bothHear.map(called)); tellBoth()
    case "turn": // =flat or =upright: the device is turned
      for case let w as UIWindowScene in UIApplication.shared.connectedScenes { w.requestGeometryUpdate(.iOS(interfaceOrientations: v == "flat" ? .landscapeRight : .portrait)) }
      try? await Task.sleep(for: .seconds(1.2))
    case "tell": // what stands on the page, in words
      print("STAGE page", page.rawValue, "cats", cats.count, "chats", chats.count, "jobs", reach.board.jobs.count)
      for m in corner.lines { print("STAGE", m.author, m.failure?.detail ?? Transcript.oneLine(Watch.words(m), 220)) }
      if let p = corner.problem { print("STAGE problem", p) }
    default: return false
    }
    return true
  }
}
