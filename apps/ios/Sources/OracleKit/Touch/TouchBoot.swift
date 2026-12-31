import OracleCore
import SwiftUI
import UIKit

/// Starts the app: with the server it was connected to, or with none yet (it then shows how to connect). Arguments, for a picture or a check:
/// `--server ADDRESS` for one run with another server, `--do STEPS` (Stage), `--lang`, `--look`, `--text`
@MainActor @Observable public final class Boot {
  public private(set) static var shared: Boot!
  /// steps that only the pages know (Stage). false: not one of them
  @ObservationIgnored public var ownStep: ((_ name: String, _ value: String) async -> Bool)?
  /// a run for a picture: nothing of it is remembered
  @ObservationIgnored public let isStage: Bool
  public private(set) var server: Server?
  /// the line to it; one that leads nowhere while there is no server
  public private(set) var link: ServerLine
  /// another one for every connection: a window is made anew, so nothing of the old one stays on the screen
  public private(set) var round = 0
  /// false: nobody to talk to yet, show how to connect
  public var isOpen: Bool { server != nil }
  @ObservationIgnored private let arguments = CommandLine.arguments
  @ObservationIgnored private var isLaunched = false
  @ObservationIgnored private var left: Date?
  @ObservationIgnored private var finishing = UIBackgroundTaskIdentifier.invalid

  /// call it first, in the App's init
  public static func begin() { shared = Boot() }
  private func argument(_ name: String) -> String? { arguments.firstIndex(of: "--" + name).flatMap { $0 + 1 < arguments.count ? arguments[$0 + 1] : nil } }
  private init() {
    let args = CommandLine.arguments
    func value(_ name: String) -> String? { args.firstIndex(of: "--" + name).flatMap { $0 + 1 < args.count ? args[$0 + 1] : nil } }
    Called.ownWords = { several in MainActor.assumeIsolated { several ? L("หลายข้อ หรือตอบเอง", "Several, or my own words") : L("ตอบเอง", "My own words") } }
    isStage = value("do") != nil
    if isStage {
      let p = Prefs.shared
      p.saves = false
      p.lang = Lang(rawValue: value("lang") ?? "") ?? .th
      p.textSize = ["small": .small, "large": .large][value("text") ?? ""] ?? .normal
      p.look = Look(rawValue: value("look") ?? "") ?? .light
    }
    let asked = value("server").flatMap(Server.read) ?? (isStage ? nil : Server.saved ?? Server.given())
    server = asked
    link = Self.link(asked)
    if isOpen { link.start() }
  }
  /// what this device remembers is kept for each server apart
  private static func link(_ s: Server?) -> ServerLine {
    let folder = s.map { URL.applicationSupportDirectory.appending(path: "purrclaws/\($0.folder)") } ?? FileManager.default.temporaryDirectory.appending(path: "nobody")
    return ServerLine(reach: PurrReach(base: s?.address ?? HTTPPurr.home, token: s?.token, folder: folder.appending(path: "faces")), files: Files(folder))
  }

  // ── whom to talk to ──
  public func connect(_ s: Server) { if !isStage { s.save() }; refused = nil; swap(s) }
  /// The server no longer takes this device's key: back to the first screen, which already has the address and says what to do
  public func pairAgain() { refused = server; leave() }
  /// the server that wants to be paired again
  @ObservationIgnored private(set) var refused: Server?
  /// away from this server, back to the first screen
  public func leave() { if !isStage { Server.forget() }; swap(nil) }
  private func swap(_ s: Server?) {
    link.stop()
    (server, link) = (s, Self.link(s))
    round += 1
    if isOpen { link.start() }
  }

  // ── the app's life ──
  func launched() {
    guard !isLaunched else { return }
    isLaunched = true
    Prefs.shared.apply()
    if isStage { Task { await Stage.run(self, argument("do") ?? "") } }
  }
  /// `purrclaws://chat/<id>` opens that chat: the pages know how. Any app and any web page can open such an address, so it does nothing else
  @ObservationIgnored public var ownChat: ((ChatID) -> Void)?
  func open(_ u: URL) {
    guard isOpen, u.host() == "chat", let id = u.path(percentEncoded: true).dropFirst().removingPercentEncoding, !id.isEmpty else { return }
    ownChat?(id)
  }
  /// something of the person's own is still on its way out: words with their pictures, a chat that is being begun
  @ObservationIgnored public var ownWork: () -> Bool = { false }

  /// After a sleep every line is dead without having said a word: new ones are quicker than finding out. iOS never says that the app slept; a clock that ticks every second does
  @ObservationIgnored private var ticked = Date.now
  @ObservationIgnored private var hasSlept = false
  func cameToFront() {
    guard let since = left else { return }
    left = nil
    guard isOpen else { return }
    if link.isResting || hasSlept || max(since, ticked).timeIntervalSinceNow < -4 { link.comeBack() } else if case .offline = link.connection { link.comeBack() }
  }
  /// In the background iOS gives about half a minute: what the person sent goes out in it. Then the line is closed, and the server goes on alone
  func isBehind() {
    (left, ticked, hasSlept) = (.now, .now, false)
    Task { while left != nil { try? await Task.sleep(for: .seconds(1)); if ticked.timeIntervalSinceNow < -4 { hasSlept = true }; ticked = .now } }
    guard isOpen, finishing == .invalid else { return }
    finishing = UIApplication.shared.beginBackgroundTask { [weak self] in MainActor.assumeIsolated { self?.finished() } }
    Task { repeat { try? await Task.sleep(for: .seconds(1)) } while finishing != .invalid && (ownWork() || (left ?? .distantPast).timeIntervalSinceNow > -5); finished() }
  }
  private func finished() {
    guard finishing != .invalid else { return }
    if left != nil { link.rest() }
    UIApplication.shared.endBackgroundTask(finishing)
    finishing = .invalid
  }
}

/// `@UIApplicationDelegateAdaptor(KitDelegate.self) var delegate` in the app
public final class KitDelegate: NSObject, UIApplicationDelegate {
  public func application(_ a: UIApplication, didFinishLaunchingWithOptions o: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
    let c = NotificationCenter.default
    func on(_ n: Notification.Name, _ then: @escaping @MainActor (Boot) -> Void) { c.addObserver(forName: n, object: nil, queue: .main) { _ in MainActor.assumeIsolated { then(Boot.shared) } } }
    on(UIApplication.didBecomeActiveNotification) { $0.cameToFront() }
    on(UIApplication.didEnterBackgroundNotification) { $0.isBehind() }
    // the menu bar of an iPad comes with a "Find" for views we do not have: it does nothing here, and it keeps ⌘F and ⌘G
    let menu = UIMainMenuSystem.Configuration()
    menu.findingPreference = .removed
    UIMainMenuSystem.shared.setBuildConfiguration(menu)
    return true
  }
}

/// the root of a window: how to connect while there is nobody to talk to, else the pages
public struct Doorway<Content: View>: View {
  let style: ConnectStyle, content: () -> Content
  public init(_ style: ConnectStyle, @ViewBuilder content: @escaping () -> Content) { self.style = style; self.content = content }
  public var body: some View {
    let boot = Boot.shared!
    Group { if boot.isOpen { content().id(boot.round) } else { ConnectView(style) } }
      .onAppear { boot.launched(); Prefs.shared.apply() }.onOpenURL { boot.open($0) }
  }
}
