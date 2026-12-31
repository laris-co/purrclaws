import Foundation

/// a refusal with purrbot's own words; status 0: no connection
public struct PurrError: Error, Equatable, Sendable, LocalizedError {
  public var status: Int
  public var message: String
  public var writer: String?
  public init(status: Int, message: String, writer: String? = nil) { (self.status, self.message, self.writer) = (status, message, writer) }
  public var errorDescription: String? { message }
  /// purrbot did not answer at all. The kit has the words for a person (Say.problem)
  public static let noConnection = PurrError(status: 0, message: "no connection")
  /// a file that was picked, but cannot be read
  public static let unreadable = PurrError(status: 0, message: "no file")
  /// purrbot leaves out what comes after the tenth
  public static let tooMany = PurrError(status: 0, message: "too many files")
  /// purrbot's own words for it. Asked here first: nobody waits for a film to be sent, only to have it refused
  public static let tooLarge = PurrError(status: 0, message: "file over 20 MB")
  /// a yes that did nothing: somebody answered first, or it had waited too long
  public static let late = PurrError(status: 0, message: "answered already")
  /// the terminal asks something else by now: the answer was kept back
  public static let another = PurrError(status: 0, message: "another question")
  /// words for a chat that asks something: they would be taken for the answer
  public static let asks = "it asks something"
  /// what `message` says when the server wants this device to be paired (again)
  public static let unpaired = "not paired"
  /// something answers at that address, and the server behind it does not run
  public static let shut = "not open"
  /// Tailscale is off on this device
  public static let noTailnet = "Tailscale is off"
  /// a chat, or a cat, that is not there (any more)
  public static let gone = "it is not there any more", noPlace = "no such place"
}

/// what the app asks of the server, one request after the other. (PurrReach makes of it what the pages show)
public final class HTTPPurr: @unchecked Sendable {
  public let base: URL
  /// a device that is not the computer itself shows this pairing key with every request
  private let token: String?
  private var _quick: URLSession
  private var _long: URLSession
  /// PURRBOT_URL when it is an address, else this Mac's purrbot
  public static var home: URL { ProcessInfo.processInfo.environment["PURRBOT_URL"].flatMap { URL(string: $0) }.flatMap { $0.host == nil ? nil : $0 } ?? URL(string: "http://127.0.0.1:4747")! }
  public init(base: URL = HTTPPurr.home, token: String? = nil) {
    self.base = base
    self.token = token
    (_quick, _long) = Self.lines()
  }
  private static func lines() -> (URLSession, URLSession) {
    let q = URLSessionConfiguration.ephemeral
    q.timeoutIntervalForRequest = 30
    q.httpMaximumConnectionsPerHost = 8
    // a turn may be silent for many minutes while a command runs
    let l = URLSessionConfiguration.ephemeral
    l.timeoutIntervalForRequest = 24 * 3600
    l.timeoutIntervalForResource = 48 * 3600
    l.httpMaximumConnectionsPerHost = 40
    return (URLSession(configuration: q), URLSession(configuration: l))
  }
  private let lock = NSLock()
  private var quick: URLSession { lock.withLock { _quick } }
  private var long: URLSession { lock.withLock { _long } }
  public func renew() {
    let new = Self.lines(), old = lock.withLock { let o = (_quick, _long); (_quick, _long) = new; return o }
    for s in [old.0, old.1] { s.getAllTasks { $0.forEach { $0.cancel() } } }
    // closed a little later: a request that took the old lines in this very moment would end the app if they were closed already
    Task { try? await Task.sleep(for: .seconds(2)); old.0.invalidateAndCancel(); old.1.invalidateAndCancel() }
  }

  func request(_ method: String, _ path: String, _ body: Data? = nil, type: String = "application/json") -> URLRequest {
    var r = URLRequest(url: URL(string: path, relativeTo: base)!)
    r.httpMethod = method
    r.cachePolicy = .reloadIgnoringLocalCacheData
    if let token { r.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
    if let body { r.httpBody = body; r.setValue(type, forHTTPHeaderField: "Content-Type") }
    return r
  }
  static func refusal(_ status: Int, _ data: Data) -> PurrError {
    let e = try? JSONDecoder().decode(WireError.self, from: data)
    if status == 401 { return PurrError(status: 401, message: PurrError.unpaired) }
    return PurrError(status: e?.was ?? status, message: e?.error ?? "purrbot HTTP \(status)", writer: e?.writer?.by)
  }
  private func send(_ r: URLRequest) async throws -> (Data, HTTPURLResponse) {
    do {
      let (d, resp) = try await quick.data(for: r)
      let h = resp as! HTTPURLResponse
      guard (200..<300).contains(h.statusCode) || h.statusCode == 304 else { throw Self.refusal(h.statusCode, d) }
      return (d, h)
    } catch let e as PurrError { throw e } catch { throw PurrError.noConnection }
  }
  func fetch(_ path: String, wait: Double = 30) async throws -> Data { var r = request("GET", path); r.timeoutInterval = wait; return try await send(r).0 }
  func get<T: Decodable>(_ path: String, wait: Double = 30) async throws -> T { var r = request("GET", path); r.timeoutInterval = wait; return try JSONDecoder().decode(T.self, from: await send(r).0) }
  struct Empty: Encodable {}
  /// wait: a yes or a no is given from the lock screen too, and there iOS gives about half a minute for all of it
  @discardableResult func post<B: Encodable>(_ path: String, _ body: B, method: String = "POST", wait: Double = 30) async throws -> Data {
    var r = try request(method, path, JSONEncoder().encode(body))
    r.timeoutInterval = wait
    return try await send(r).0
  }
  func send<T: Decodable>(_ d: Data, to path: String, wait: Double) async throws -> T {
    var r = request("POST", path, d, type: "application/octet-stream")
    r.timeoutInterval = wait
    return try JSONDecoder().decode(T.self, from: await send(r).0)
  }
  func esc(_ s: String) -> String { s.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(.init(charactersIn: "-_.~"))) ?? s }

  public func sessions() async throws -> [WireSession] { try await get("/api/sessions?limit=500") }
  public func transcript(_ session: String, etag: String?) async throws -> (messages: [WireMessage], etag: String?)? {
    // (with the time of every message, which a page does not ask for)
    var r = request("GET", "/api/sessions/\(esc(session))?times=1")
    r.timeoutInterval = 60
    if let etag { r.setValue(etag, forHTTPHeaderField: "If-None-Match") }
    let (d, h) = try await send(r)
    if h.statusCode == 304 { return nil }
    return (try JSONDecoder().decode([WireMessage].self, from: d), h.value(forHTTPHeaderField: "Etag"))
  }
  public func states() async throws -> [WireSessionState] { try await get("/api/session-states") }
  public func approvals() async throws -> [WireApproval] { try await get("/api/approvals") }
  public func turn(_ t: TurnRequest) -> AsyncThrowingStream<WireTurnEvent, Error> { lines("/api/turn", t) }
  /// an answer that comes line by line, each one a JSON value. silence: so many seconds without a line, and the connection counts as dead
  func lines<B: Encodable, T: Decodable & Sendable>(_ path: String, _ body: B, silence: Double? = nil) -> AsyncThrowingStream<T, Error> {
    let body = try? JSONEncoder().encode(body)
    return AsyncThrowingStream { c in
      let task = Task {
        do {
          var r = request("POST", path, body)
          if let silence { r.timeoutInterval = silence }
          let (bytes, resp) = try await self.long.bytes(for: r)
          let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
          guard status == 200 else {
            var d = Data()
            for try await b in bytes { d.append(b) }
            throw Self.refusal(status, d)
          }
          // at the line feed alone: `bytes.lines` also breaks at U+2028 and its kin, and those may stand in a JSON string as they are
          var line = Data()
          for try await b in bytes {
            if b != 10 { line.append(b); continue }
            if let e = try? JSONDecoder().decode(T.self, from: line) { c.yield(e) }
            line.removeAll(keepingCapacity: true)
          }
          c.finish()
        } catch let e as PurrError { c.finish(throwing: e) } catch { c.finish(throwing: PurrError.noConnection) }
      }
      c.onTermination = { _ in task.cancel() }
    }
  }
  private struct Stop: Encodable { var turnId: String; var sessionId: String? }
  public func stop(turn: String, session: String?) async throws { try await post("/api/turn/stop", Stop(turnId: turn, sessionId: session)) }
  private struct Verdict: Encodable { var allow: Bool; var always: Bool?; var reason: String? }
  public func approve(_ id: String, allow: Bool, always: Bool, reason: String?) async throws { try await post("/api/approvals/\(esc(id))", Verdict(allow: allow, always: always ? true : nil, reason: reason), wait: 15) }
  public func teams() async throws -> [WireTeamRow] { try await get("/api/workspaces") }
  public func team(_ id: String) async throws -> WireTeam { try await get("/api/workspaces/\(esc(id))") }
  public func rooms() async throws -> [WireRoom] { try await get("/api/rooms") }
  public func room(_ id: String) async throws -> WireRoom { try await get("/api/rooms/\(esc(id))") }
  private struct Said: Encodable { var text: String }
  public func post(_ text: String, room: String) async throws { try await post("/api/rooms/\(esc(room))/messages", Said(text: text)) }
  public func tasks() async throws -> [WireTask] { try await get("/api/tasks") }
  private struct NewTask: Encodable { var workspace: String; var bot: String; var title: String; var detail: String; var run: Bool }
  public func newTask(team: String, bot: String, title: String, detail: String, run: Bool) async throws -> WireTask { try JSONDecoder().decode(WireTask.self, from: await post("/api/tasks", NewTask(workspace: team, bot: bot, title: title, detail: detail, run: run))) }
  public func runTask(_ id: String) async throws { try await post("/api/tasks/\(esc(id))/run", Empty()) }
  public func upload(_ file: URL, name: String, mediaType: String) async throws -> WireUpload {
    guard let size = (try? FileManager.default.attributesOfItem(atPath: file.resolvingSymlinksInPath().path))?[.size] as? Int else { throw PurrError.unreadable }
    guard size <= 20 << 20 else { throw PurrError.tooLarge }
    guard let d = try? Data(contentsOf: file) else { throw PurrError.unreadable }
    return try JSONDecoder().decode(WireUpload.self, from: await send(request("POST", "/api/upload?name=\(esc(name))&type=\(esc(mediaType))", d, type: "application/octet-stream")).0)
  }
  public func picture(_ path: String) async throws -> Data { try await send(request("GET", "/api/file?path=\(esc(path))")).0 }
  private struct Bot: Encodable { var key: String; var folder: String }
  public func looks(_ folders: [String]) async throws -> [String: WireLook] {
    let keys = folders.map { f in (f as NSString).lastPathComponent.hasSuffix("-oracle") ? "oracle:\((f as NSString).lastPathComponent)" : f }
    let got = try JSONDecoder().decode([String: WireLook].self, from: await post("/api/bots/identities", zip(keys, folders).map { Bot(key: $0, folder: $1) }))
    return Dictionary(zip(folders, keys).compactMap { f, k in got[k].map { (f, $0) } }, uniquingKeysWith: { a, _ in a })
  }
  public func icon(_ address: String) async throws -> Data { try await send(request("GET", address)).0 }
  /// who answers at this address, and does it take this key? For the screen that connects a phone.
  /// session: nil in a chat that has no words yet
  public func choice(_ cwd: String, _ session: String?) async throws -> WireChoice { try await get("/api/model-choice?cwd=\(esc(cwd))" + (session.map { "&session=\(esc($0))" } ?? "")) }
  private struct Chosen: Encodable { var cwd: String, session: String?, model: String? }
  public func choose(_ model: String?, _ cwd: String, _ session: String?) async throws -> WireChoice { try JSONDecoder().decode(WireChoice.self, from: await post("/api/model-choice", Chosen(cwd: cwd, session: session, model: model), method: "PUT")) }
  public func info() async throws -> WireInfo { try await get("/api/info") }
  public func events() -> AsyncThrowingStream<WireEvent, Error> {
    AsyncThrowingStream { c in
      let task = Task {
        do {
          var r = request("GET", "/api/events")
          // purrbot pings every 15 s: 45 s of silence is a dead connection
          r.timeoutInterval = 45
          let (bytes, resp) = try await long.bytes(for: r)
          let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
          guard status == 200 else { throw PurrError(status: status, message: status == 401 ? PurrError.unpaired : "purrbot HTTP \(status)") }
          for try await line in bytes.lines where line.hasPrefix("data:") {
            if let e = try? JSONDecoder().decode(WireEvent.self, from: Data(line.dropFirst(5).utf8)) { c.yield(e) }
          }
          c.finish()
        } catch let e as PurrError { c.finish(throwing: e) } catch { c.finish(throwing: PurrError.noConnection) }
      }
      c.onTermination = { _ in task.cancel() }
    }
  }
}
