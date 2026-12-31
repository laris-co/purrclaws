import OracleCore
import OracleKit
import SwiftUI

/// one new chat, from the choice of a team to the first words in it
@MainActor @Observable final class Opener {
  enum Step: Equatable {
    case choosing, opening, saying
    /// it is there, but the first words did not go out, and why
    case half(Session, String)
    case failed(String)
  }
  @ObservationIgnored private let desk: Desk
  private(set) var step = Step.choosing
  private(set) var machine: String?
  private(set) var crew: String?
  var search = ""
  var folder: Folder?
  var words = ""
  private(set) var folders: [Account: [Folder]] = [:]
  private(set) var troubles: [Account: String] = [:]

  init(_ desk: Desk, _ machine: String?, _ crew: String?) {
    self.desk = desk
    // the first one, until somebody picks another
    if let m = machine ?? choices.first?.id { pick(machine: m) }
    if let crew { pick(crew: crew) }
  }

  // ── what one can choose ──
  /// every workspace, and the folders that are nobody's: those with cats first
  var choices: [Machine] { desk.machines.filter { $0.id != Place.rooms && !$0.crews.isEmpty } }
  var at: Machine? { desk.machines.first { $0.id == machine } }
  var to: Crew? { at?.crews.first { $0.id == crew } }
  var isBusy: Bool { step == .opening || step == .saying }
  var canOpen: Bool { to != nil && folder != nil && (step == .choosing || isFailed) }
  private var isFailed: Bool { if case .failed = step { true } else { false } }
  /// the folders there are still on their way
  var isLooking: Bool { to.map { folders[$0.account] == nil && troubles[$0.account] == nil } ?? false }
  func pick(machine id: String) {
    machine = id
    let c = at?.crews ?? []
    crew = c.first?.id
    changed()
  }
  func pick(crew id: String) { crew = id; changed() }
  /// another account has other folders. The same oracle stays chosen when it is there, too
  private func changed() {
    if case .failed = step { step = .choosing }
    guard let a = to?.account else { folder = nil; return }
    let was = folder?.soul
    if let all = folders[a] { folder = was.flatMap { w in all.first { $0.soul == w } }; return }
    folder = nil
    Task {
      do { folders[a] = try await desk.reach.folders(of: a); troubles[a] = nil } catch { troubles[a] = Say.problem(error.localizedDescription) }
      if to?.account == a, folder == nil, let was { folder = folders[a]?.first { $0.soul == was } }
    }
  }
  /// the cats of that team, in its order; every word has to fit somewhere
  var found: [Folder] {
    guard let c = to, let all = folders[c.account] else { return [] }
    let w = search.lowercased().split(separator: " "), team = Set(c.sessions.map(\.cwd))
    return all.filter { f in (at?.isLoose == true || at?.only != nil || team.contains(f.path)) && w.allSatisfy { "\(f.soul) \(f.name)".lowercased().contains($0) } }
  }
  /// it has so many chats already
  func already(_ f: Folder) -> Int { desk.reach.board.souls.first { $0.id == f.soul }?.bodies.count { !$0.isNew } ?? 0 }

  // ── doing it ──
  func open() {
    guard canOpen, let c = to, let f = folder else { return }
    step = .opening
    run { try await self.go(on: self.desk.reach.open(f, in: c.session, of: c.account)) }
  }
  private func run(_ it: @escaping () async throws -> Void) { Task { do { try await it() } catch { step = .failed(Say.problem(error.localizedDescription)) } } }
  private func go(on r: NewPane) async throws {
    guard case .ready(let b) = try await desk.reach.settle(r) else { throw PurrError(status: 0, message: PurrError.noPlace) }
    let w = words.trimmingCharacters(in: .whitespacesAndNewlines)
    if !w.isEmpty {
      step = .saying
      do { try await desk.reach.type(w, into: b.id) } catch { step = .half(b, Say.problem((error as? PurrError)?.message ?? error.localizedDescription)); return }
      Boot.shared.store.files.wrote(to: b)
    }
    // (the first words gave the chat an id: the one that has the same seat)
    let now = desk.reach.board.souls.lazy.flatMap(\.bodies).first { $0.pane == b.pane && $0.place == b.place } ?? b
    desk.arrived(now)
    desk.read(now)
  }
  /// back to everything there is
  func leave() {
    if case .half(let b, _) = step { desk.arrived(b) } else { desk.leave() }
  }
}
