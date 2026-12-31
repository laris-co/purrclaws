import Foundation
import Observation

/// what the pages read: everybody there is, and what they were given to do
@MainActor @Observable public final class ReachBoard {
  public internal(set) var souls: [Soul] = []
  /// the workspaces with their teams (CatHouse)
  public internal(set) var accounts: [AccountState] = []
  /// by a soul's id: its picture and its colour
  public internal(set) var faces: [String: Face] = [:]
  /// what each cat was given to do, the newest first; `bot` is the id of its soul
  public internal(set) var jobs: [Job] = []
  /// when the server was heard last
  public internal(set) var looked: Date?
  /// By a body's id: when it changed last. In `souls` that may be older. Not observed: whoever shows it is drawn anew by its chat
  @ObservationIgnored public private(set) var changes: [String: Double] = [:]
  public nonisolated init() {}
  /// with several at work a chat has grown at every look, and nobody sees that in a list: the views hear only of what they show
  func take(_ now: [Soul]) {
    changes = Dictionary(now.flatMap(\.bodies).map { ($0.id, $0.changed) }, uniquingKeysWith: { a, _ in a })
    if souls.map(\.seen) != now.map(\.seen) { souls = now }
  }
  public func body(_ chat: ChatID?) -> Body? { chat.flatMap { c in souls.lazy.flatMap(\.bodies).first { $0.chat == c } } }
  public func soul(of chat: ChatID?) -> Soul? {
    guard let chat else { return nil }
    let all = souls
    // (asked for everybody on a page, and that many times with every bit of news. The same list compares by its storage alone)
    if whose.of != all { whose = (all, Dictionary(all.enumerated().flatMap { i, s in s.bodies.map { ($0.chat, i) } }, uniquingKeysWith: { a, _ in a })) }
    return whose.at[chat].map { all[$0] }
  }
  @ObservationIgnored private var whose: (of: [Soul], at: [ChatID: Int]) = ([], [:])
}
