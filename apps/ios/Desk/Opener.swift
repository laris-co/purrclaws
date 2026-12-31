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
  private(set) var workspace: String?
  private(set) var team: String?
  var search = ""
  var folder: Folder?
  var words = ""
  private(set) var folders: [String: [Folder]] = [:]
  private(set) var troubles: [String: String] = [:]

  init(_ desk: Desk, _ workspace: String?, _ team: String?) {
    self.desk = desk
    // the first one, until somebody picks another
    if let m = workspace ?? choices.first?.id { pick(workspace: m) }
    if let team { pick(team: team) }
  }

  // ── what one can choose ──
  /// every workspace, and the folders that are nobody's: those with cats first
  var choices: [Workspace] { desk.workspaces.filter { $0.id != Place.rooms && !$0.teams.isEmpty } }
  var at: Workspace? { desk.workspaces.first { $0.id == workspace } }
  var to: Team? { at?.teams.first { $0.id == team } }
  var isBusy: Bool { step == .opening || step == .saying }
  var canOpen: Bool { to != nil && folder != nil && (step == .choosing || isFailed) }
  private var isFailed: Bool { if case .failed = step { true } else { false } }
  /// the folders there are still on their way
  var isLooking: Bool { to.map { folders[$0.space] == nil && troubles[$0.space] == nil } ?? false }
  func pick(workspace id: String) {
    workspace = id
    let c = at?.teams ?? []
    team = c.first?.id
    changed()
  }
  func pick(team id: String) { team = id; changed() }
  /// another workspace has other cats. The same one stays chosen when it is there, too
  private func changed() {
    if case .failed = step { step = .choosing }
    guard let a = to?.space else { folder = nil; return }
    let was = folder?.soul
    if let all = folders[a] { folder = was.flatMap { w in all.first { $0.soul == w } }; return }
    folder = nil
    Task {
      do { folders[a] = try await desk.reach.folders(of: a); troubles[a] = nil } catch { troubles[a] = Say.problem(error.localizedDescription) }
      if to?.space == a, folder == nil, let was { folder = folders[a]?.first { $0.soul == was } }
    }
  }
  /// the cats of that team, in its order; every word has to fit somewhere
  var found: [Folder] {
    guard let c = to, let all = folders[c.space] else { return [] }
    let w = search.lowercased().split(separator: " "), team = Set(c.sessions.map(\.cwd))
    return all.filter { f in (at?.isLoose == true || at?.only != nil || team.contains(f.path)) && w.allSatisfy { "\(f.soul) \(f.name)".lowercased().contains($0) } }
  }
  /// it has so many chats already
  func already(_ f: Folder) -> Int { desk.reach.board.souls.first { $0.id == f.soul }?.bodies.count { !$0.isNew } ?? 0 }

  // ── doing it ──
  func open() {
    guard canOpen, let c = to, let f = folder else { return }
    step = .opening
    Task { do { try await go(desk.reach.open(f, of: c.space)) } catch { step = .failed(Say.problem((error as? PurrError)?.message ?? error.localizedDescription)) } }
  }
  private func go(_ b: Session) async throws {
    let w = words.trimmingCharacters(in: .whitespacesAndNewlines)
    if !w.isEmpty {
      step = .saying
      do { try await desk.reach.type(w, into: b.id) } catch { step = .half(b, Say.problem((error as? PurrError)?.message ?? error.localizedDescription)); return }
      Boot.shared.link.files.wrote(to: b)
    }
    // (the first words gave the chat an id: the one that has the same seat)
    let now = desk.reach.board.souls.lazy.flatMap(\.bodies).first { $0.seat == b.seat && $0.place == b.place } ?? b
    desk.arrived(now)
    desk.read(now)
  }
  /// back to everything there is
  func leave() {
    if case .half(let b, _) = step { desk.arrived(b) } else { desk.leave() }
  }
}
