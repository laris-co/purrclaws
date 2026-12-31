import CryptoKit
import Foundation
import Observation

/// The line to the server. Who there is and what they do comes over it by itself (`PurrReach.events`); here is only whether it holds, and that it is taken up again.
@MainActor @Observable public final class ServerLine {
  public let reach: PurrReach
  public let files: Files
  public private(set) var connection = Connection.connecting
  @ObservationIgnored private var line: Task<Void, Never>?
  @ObservationIgnored public private(set) var isResting = false

  public init(reach: PurrReach, files: Files) { (self.reach, self.files) = (reach, files) }

  public func start() {
    guard line == nil else { return }
    isResting = false
    line = Task { [weak self, reach] in
      var wait = 0.5
      while !Task.isCancelled {
        do {
          try await reach.follow { await MainActor.run { wait = 0.5; self?.connection = .online } }
          if Task.isCancelled { return }
          self?.connection = .offline("")
        } catch { if Task.isCancelled { return }; self?.connection = .offline((error as? PurrError)?.message ?? error.localizedDescription) }
        try? await Task.sleep(for: .seconds(wait))
        // somebody looks at it, and waits
        wait = min(wait * 2, 4)
      }
    }
  }
  public func stop() { line?.cancel(); line = nil }
  /// nobody looks: the line is closed, and nothing says so on the screen. `comeBack` opens it again
  public func rest() { stop(); isResting = true }
  /// try it now instead of at the end of the wait
  public func reconnect() { stop(); connection = .connecting; reach.renew(); start() }
  /// The app was away: iOS suspends it, and its lines are dead without saying so. New ones, and what was missed. Nothing on the screen says so unless it fails
  public func comeBack() { stop(); reach.renew(); start() }

  // ── pictures that lie on the server ──
  /// where this device can read a picture: its own file, else a copy fetched once and kept while there is room
  public func shown(_ a: Attachment) async -> URL? {
    if let l = a.local, !l.isFileURL || FileManager.default.fileExists(atPath: l.path) { return l }
    guard a.isImage, !a.path.isEmpty else { return nil }
    // (the same path may hold another picture in another message)
    let name = SHA256.hash(data: Data((a.id + a.path).utf8)).prefix(8).map { String($0, radix: 16) }.joined(), copy = URL.cachesDirectory.appending(path: "purrclaws-\(name).\((a.path as NSString).pathExtension)")
    if FileManager.default.fileExists(atPath: copy.path) { return copy }
    guard let d = try? await reach.picture(a.path), !d.isEmpty, (try? d.write(to: copy, options: .atomic)) != nil else { return nil }
    return copy
  }
}

/// what this device remembers for a server: who is pinned, and when the person wrote to whom. One small file each
@Observable public final class Files: @unchecked Sendable {
  public let folder: URL
  /// `Body.spot` of each, in the person's order
  public private(set) var pinned: [String]
  /// when the person wrote to somebody last, ms, by spot
  public private(set) var written: [String: Double]
  /// every time of the last three days, the oldest first: who is talked to a lot (Talks.swift)
  public private(set) var talks: [String: [Double]]

  public init(_ folder: URL) {
    self.folder = folder
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    func read<T: Decodable>(_ name: String) -> T? { (try? Data(contentsOf: folder.appending(path: name))).flatMap { try? JSONDecoder().decode(T.self, from: $0) } }
    (pinned, written, talks) = (read("pins.json") ?? [], read("written.json") ?? [:], read("talks.json") ?? [:])
  }
  private func write<T: Encodable>(_ v: T, _ name: String) { try? JSONEncoder().encode(v).write(to: folder.appending(path: name), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication]) }
  public func pin(_ change: (inout [String]) -> Void) {
    var next = pinned
    change(&next)
    if next != pinned { pinned = next; write(next, "pins.json") }
  }
  /// the person wrote to this one, or answered it
  public func wrote(to b: Body) {
    let now = Date.now.timeIntervalSince1970 * 1000
    written[b.spot] = now
    talks = Talks.adding([b.spot: now], to: talks)
    write(written, "written.json")
    write(talks, "talks.json")
  }
  /// as if nothing had been said: it is no longer one that is talked to a lot
  public func forgetsTalks(_ spot: String) { talks[spot] = nil; write(talks, "talks.json") }
}

/// what something is called that has no name of its own, and its colour
public enum Called {
  private static let palette = ["#C9A227", "#3F8F6B", "#4A6FD0", "#B5702A", "#8A4F9D", "#B23A48", "#2F7F8E", "#6B7A2F", "#C2577A", "#5B6472"]
  /// the same colour for the same name, on every start
  public static func colour(_ s: String) -> String { palette[Int(s.utf8.reduce(UInt32(7)) { $0 &* 31 &+ UInt32($1) } % UInt32(palette.count))] }
  /// "night-watch" -> "Night Watch"
  public static func title(_ slug: String) -> String { slug.replacingOccurrences(of: #"[ -][Oo]racle$"#, with: "", options: .regularExpression).split(separator: "-").map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined(separator: " ") }
  static func trim(_ path: String) -> String { path.count > 1 && path.hasSuffix("/") ? String(path.dropLast()) : path }
  /// a short name for a file, out of an address
  static func sum(_ s: String) -> String { String(s.utf8.reduce(UInt32(2_166_136_261)) { ($0 ^ UInt32($1)) &* 16_777_619 }, radix: 36) }
  /// what the choice "in my own words" is called; the kit has the words
  nonisolated(unsafe) public static var ownWords: (_ several: Bool) -> String = { _ in "…" }
}
