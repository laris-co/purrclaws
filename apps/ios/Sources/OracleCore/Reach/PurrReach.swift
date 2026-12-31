import Foundation

/// The cats of a purrclaws server, seen from an iPad or an iPhone, as the pages ask for them (what stands where: CatHouse).
///   Words go out as a turn, and its answer is on the screen while it is written.
///   A card that waits for a yes is the question on a screen (`menu`, `choose`).
///   Nothing is asked for again and again: the server says what has changed (GET /api/events), and only that is asked for.
public final class PurrReach: @unchecked Sendable {
  public let board = ReachBoard()
  private let line: HTTPPurr
  /// where the pictures of the cats are kept, and beside them how far each chat was read
  private let folder: URL
  private var seenFile: URL { folder.deletingLastPathComponent().appending(path: "seen.json") }
  private let lock = NSLock()
  private var house = CatHouse()
  /// everybody by the id of the chat, as the house had them last
  private var herd: [String: Body] = [:]

  public init(base: URL, token: String?, folder: URL) {
    (line, self.folder) = (HTTPPurr(base: base, token: token), folder)
    if let d = try? Data(contentsOf: seenFile), let had = try? JSONDecoder().decode([String: Double].self, from: d) { house.seen = had }
  }
  /// who answers at this address, and does it take this device?
  public static func hello(_ base: URL, token: String?) async throws -> WireInfo {
    do { return try await HTTPPurr(base: base, token: token).info() } catch let e as PurrError where e.status == 502 { throw PurrError(status: 502, message: PurrError.shut) }
  }
  public func renew() { line.renew() }

  // ── what comes by itself ──
  private enum Want: CaseIterable { case spaces, chats, works, asks, groups, tasks }
  private var wants: Set<Want> = [], isAsking = false

  /// Follows the server until the line breaks. told: everything was read once
  func follow(_ told: @Sendable () async -> Void) async throws {
    // (once a minute everything is asked for again, in case a word was lost)
    let again = Task { while !Task.isCancelled { try? await Task.sleep(for: .seconds(Thrift.shared.wait(60))); if !Task.isCancelled { want(Set(Want.allCases)) } } }
    defer { again.cancel() }
    for try await e in line.events() { if e.type == "hello" { try await load(Set(Want.allCases)); await publish(); await told() } else { await hears(e) } }
  }
  /// (a turn names several things at once, and a long one says every second that its chat has grown)
  private func hears(_ e: WireEvent) async {
    switch e.type {
    case "working.changed", "turn.started", "turn.ended":
      let ids = Set(e.ids ?? []), one = e.id
      let isNew = lock.withLock { () -> Bool in
        let was = house.works
        if e.type == "working.changed" { house.works = ids } else if let one { if e.type == "turn.started" { house.works.insert(one) } else { house.works.remove(one) } }
        return !house.works.subtracting(was).isSubset(of: Set(house.chats.map(\.sessionId)))
      }
      if isNew || e.type == "turn.ended" { want([.chats]) }
      await publish()
    case "sessions.changed":
      let ids = e.ids ?? [], at = Date.now.timeIntervalSince1970 * 1000
      lock.withLock { for i in house.chats.indices where ids.contains(house.chats[i].sessionId) { house.chats[i].lastModified = max(at, house.chats[i].lastModified) }; for id in ids { flows[id]?.isRead = false; talks[id]?.isOld = true } }
      want([.chats])
    case "approvals.changed": want([.asks])
    case "rooms.changed": lock.withLock { if let r = e.room { talks["g:" + r]?.isOld = true } }; want([.groups])
    case "tasks.changed": want([.tasks])
    case "agents.changed": want([.works])
    default: break
    }
  }
  private func want(_ w: Set<Want>) {
    guard lock.withLock({ wants.formUnion(w); let may = !isAsking; if may { isAsking = true }; return may }) else { return }
    Task {
      while true {
        let now = lock.withLock { let w = wants; wants = []; if w.isEmpty { isAsking = false }; return w }
        guard !now.isEmpty else { return }
        do { try await load(now); await publish() } catch {}
        try? await Task.sleep(for: .seconds(now.contains(.chats) ? 1.2 : 0.1))
      }
    }
  }
  private func load(_ w: Set<Want>) async throws {
    async let spaces = w.contains(.spaces) ? spaces() : nil
    async let chats = w.contains(.chats) ? line.sessions() : nil
    async let works = w.contains(.works) ? line.states() : nil
    async let asks = w.contains(.asks) ? line.approvals() : nil
    // (whoever may talk may not always see the groups or the tasks of a team: that takes nothing else away)
    async let groups = w.contains(.groups) ? try? line.rooms() : nil
    async let tasks = w.contains(.tasks) ? try? line.tasks() : nil
    let (p, c, s, a, g, t) = try await (spaces, chats, works, asks, groups, tasks)
    lock.withLock {
      if let p { house.spaces = p }
      if let c {
        // the first time ever: what was said before this device came is no news
        if house.seen.isEmpty { for x in c { house.seen[x.sessionId] = x.lastModified } }
        // one that was begun here a moment ago may not be in the list yet
        let there = Set(c.map(\.sessionId)); house.chats = c + house.chats.filter { !there.contains($0.sessionId) && flows[$0.sessionId] != nil }
      }
      if let s { house.works = Set(s.filter { $0.state == "work" }.map(\.session)).union(flows.keys) }
      if let a { house.asks = a.map { var a = $0; a.tool = Transcript.known(a.tool); return a } }
      if let g { house.groups = g }
      if let t { house.tasks = t }
    }
    if p != nil || c != nil { Task { await fetchFaces() } }
  }
  private func spaces() async throws -> [CatHouse.Members]? {
    let rows = try await line.teams().filter { $0.kind != "local" }
    return try await withThrowingTaskGroup(of: (Int, CatHouse.Members).self) { g in
      for (i, r) in rows.enumerated() { g.addTask { let t = try await self.line.team(r.id); return (i, CatHouse.Members(id: t.id, name: t.name, bots: t.bots ?? [])) } }
      return try await g.reduce(into: []) { $0.append($1) }.sorted { $0.0 < $1.0 }.map(\.1)
    }
  }
  private func publish() async {
    let (souls, spaces, jobs) = lock.withLock { let all = house.bodies(); herd = Dictionary(all.map { ($0.id, $0) }) { a, _ in a }; return (Soul.all(all), house.places(all), house.jobs) }
    await MainActor.run {
      board.take(souls)
      if board.spaces != spaces { board.spaces = spaces }
      if board.jobs != jobs { board.jobs = jobs }
      board.looked = .now
    }
  }
  /// The person has this chat before their eyes: what it said by now is no news any more
  public func sees(_ s: String) {
    let all = lock.withLock { () -> [String: Double]? in
      guard let b = herd[s], b.changed > (house.seen[s] ?? 0) else { return nil }
      house.seen[s] = b.changed
      return house.seen
    }
    guard let all else { return }
    Task { try? JSONEncoder().encode(all).write(to: seenFile, options: .atomic); await publish() }
  }

  // ── pictures ──
  private func fetchFaces() async {
    let folders = lock.withLock { Array(Set(house.cats.map(\.cwd) + house.bodies().filter { $0.space != CatHouse.rooms }.map(\.cwd))) }
    guard !folders.isEmpty, let looks = try? await line.looks(folders) else { return }
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    // (the address of a picture has its version in it: another one is another file)
    func file(_ address: String) -> URL { folder.appending(path: Called.sum(address)) }
    await withTaskGroup(of: Void.self) { g in
      for a in Set(looks.values.compactMap(\.iconUrl)) where !FileManager.default.fileExists(atPath: file(a).path) { g.addTask { [line] in if let d = try? await line.icon(a) { try? d.write(to: file(a), options: .atomic) } } }
    }
    let names = lock.withLock { Dictionary(herd.values.map { ($0.soul, $0.name) }) { a, _ in a } }
    let faces = Dictionary(looks.map { f, l in let k = Soul.key(f), u = l.iconUrl.map(file); return (k, Face(emoji: "", color: l.color ?? Called.colour(names[k] ?? k), image: u.flatMap { FileManager.default.fileExists(atPath: $0.path) ? $0 : nil })) }) { a, _ in a }
    await MainActor.run { if board.faces != faces { board.faces = faces } }
  }

  private func body(_ s: String) -> Body? { lock.withLock { herd[s] } }

  // ── reading ──
  /// what was read of the chats that were open last. isOld: it has grown since
  private struct Talk { var etag: String?, messages: [WireMessage], isOld = false, at = Date.now }
  private var talks: [String: Talk] = [:]
  /// A turn that was begun here, while its answer comes in. text: what it writes now, until the server has all of that message. isRead: nothing that is through is missing in `talks`
  private struct Flow { let turn: String; var text = "", part = 0, isWhole = false, isRead = false, n = 0 }
  private var flows: [String: Flow] = [:]
  public func isWriting(_ s: String) -> Bool { lock.withLock { flows[s]?.text.isEmpty == false } }

  public func transcript(_ s: String, etag: String?) async throws -> (messages: [WireMessage], etag: String?)? {
    guard let b = body(s) else { throw PurrError(status: 404, message: PurrError.gone) }
    if b.changed == 0, lock.withLock({ flows[s] == nil }) { return etag == "none" ? nil : ([], "none") }
    let had = lock.withLock { () -> Talk? in if let f = flows[s] { return f.isRead ? talks[s] : nil }; return talks[s].flatMap { $0.isOld || $0.at.timeIntervalSinceNow < -45 ? nil : $0 } }
    var talk: Talk
    if let had { talk = had } else {
      let kept = lock.withLock { flows[s]?.isRead = true; return talks[s] }
      do {
        if s.hasPrefix("g:") { talk = Self.read(try await line.room(String(s.dropFirst(2)))) }
        else if let got = try await line.transcript(s, etag: kept?.etag) { talk = Talk(etag: got.etag, messages: got.messages) }
        else { talk = kept ?? Talk(etag: nil, messages: []); (talk.isOld, talk.at) = (false, .now) }
      } catch let e as PurrError where e.status == 404 && lock.withLock({ flows[s] != nil }) { talk = Talk(etag: nil, messages: []) }
      lock.withLock { talks[s] = talk; while talks.count > 12, let k = talks.min(by: { $0.value.at < $1.value.at })?.key { talks[k] = nil } }
    }
    let flow = lock.withLock { flows[s] }, tag = "\(talk.etag ?? "")·\(flow?.n ?? 0)"
    if tag == etag { return nil }
    var all = talk.messages
    if let f = flow, let live = Self.live(f, after: all) { all.append(live) }
    return (all, tag)
  }
  /// the words that come in now, as one more message, as long as the server has not told them
  private static func live(_ f: Flow, after all: [WireMessage]) -> WireMessage? {
    let t = f.text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !t.isEmpty, !all.suffix(8).contains(where: { m in m.role == "assistant" && m.blocks.contains { $0.type == "text" && $0.text?.contains(t) == true } }) else { return nil }
    return WireMessage(role: "assistant", uuid: "flow-\(f.turn)-\(f.part)", at: Date.now.timeIntervalSince1970 * 1000, blocks: [WireBlock(type: "text", text: t)])
  }
  /// a group's round: whoever speaks has their name before their words
  private static func read(_ r: WireRoom) -> Talk {
    let all = (r.messages ?? []).map { m in WireMessage(role: m.from == "you" ? "user" : "assistant", uuid: m.id, at: m.at, blocks: [WireBlock(type: "text", text: m.from == "you" ? m.text : "**\(m.name)**\n\n\(m.text)")]) }
    return Talk(etag: "\(all.count) \(r.busy ?? "")", messages: all)
  }
  public func picture(_ path: String) async throws -> Data { try await line.picture(path) }
  public func upload(_ file: URL, name: String, mediaType: String) async throws -> WireUpload { try await line.upload(file, name: name, mediaType: mediaType) }

  // ── saying something ──
  /// words for one chat go out one after the other
  private var lines: [String: Task<Void, Never>] = [:]
  /// Returns when the server has taken the words. While somebody writes in that chat it takes none: these wait here, and go out when it is through
  public func type(_ text: String, files: [String] = [], into s: String) async throws {
    if s.hasPrefix("g:") {
      try await line.post(text + (files.isEmpty ? "" : (text.isEmpty ? "" : "\n\n") + "(attached: \(files.joined(separator: ", ")))"), room: String(s.dropFirst(2)))
      lock.withLock { talks[s]?.isOld = true }
      return want([.groups])
    }
    guard let b = body(s) else { throw PurrError(status: 404, message: PurrError.gone) }
    let seat = b.seat, before = lock.withLock { lines[seat] }
    let mine = Task { [self] () throws -> Void in
      await before?.value
      while true {
        try Task.checkCancellation()
        // (the first words gave it its id meanwhile)
        let now = lock.withLock { herd.values.first { $0.seat == seat && $0.place == b.place } } ?? b
        if lock.withLock({ house.works.contains(now.id) || flows[now.id] != nil }) { try await Task.sleep(for: .milliseconds(400)); continue }
        do { return try await begin(text, files, now) } catch let e as PurrError where e.status == 409 && e.writer != nil { try await Task.sleep(for: .seconds(1)) }
      }
    }
    let over = Task { _ = try? await mine.value }
    lock.withLock { lines[seat] = over }
    try await withTaskCancellationHandler { try await mine.value } onCancel: { mine.cancel() }
  }
  private func begin(_ text: String, _ files: [String], _ b: Body) async throws {
    let isNew = b.changed == 0, bot = lock.withLock { house.cats.first { $0.space == b.space && $0.cwd == b.cwd }?.bot }
    let r = TurnRequest(prompt: text.isEmpty ? Transcript.noWords : text, cwd: b.cwd, sessionId: isNew ? nil : b.id, workspace: bot == nil ? nil : b.space, bot: bot, model: nil, engine: nil,
      attachments: files.isEmpty ? nil : files.map { TurnFile(path: $0, mediaType: Transcript.mediaType($0)) }, turnId: UUID().uuidString, via: "purrclaws-app")
    try await withCheckedThrowingContinuation { (k: CheckedContinuation<Void, Error>) in
      Task { [self] in
        var session: String?
        do {
          for try await e in line.turn(r) {
            if session == nil, e.type == "error" { throw PurrError(status: e.was ?? 500, message: e.message ?? "") }
            if session == nil, let s = e.sessionId ?? (e.type == "init" ? b.id : nil) { session = s; await begun(s, r, b, isNew); k.resume() }
            if let s = session { flow(e, s) }
          }
          if session == nil { k.resume(throwing: PurrError.noConnection) }
        } catch { if session == nil { k.resume(throwing: error) } }
        // (the line may break while the server goes on: what is missing is read from the chat)
        if let s = session { lock.withLock { flows[s] = nil; talks[s]?.isOld = true; house.works.remove(s) }; await publish(); want([.chats, .works]) }
      }
    }
  }
  /// the server has the words: from now on the chat is at work, and has an id
  private func begun(_ s: String, _ r: TurnRequest, _ b: Body, _ isNew: Bool) async {
    lock.withLock {
      flows[s] = Flow(turn: r.turnId)
      house.works.insert(s)
      house.drafts.removeAll { $0.id == b.id }
      guard isNew else { return }
      house.seats[s] = b.seat
      if !house.chats.contains(where: { $0.sessionId == s }) { house.chats.insert(WireSession(sessionId: s, firstPrompt: r.prompt, cwd: r.cwd, lastModified: Date.now.timeIntervalSince1970 * 1000, tag: r.bot.map { "purrbot:\(r.workspace ?? ""):\($0)" }), at: 0) }
    }
    await publish()
  }
  private func flow(_ e: WireTurnEvent, _ s: String) {
    if e.type == "approval" || e.type == "approval_done" { want([.asks]) }
    lock.withLock {
      guard var f = flows[s] else { return }
      switch e.type {
      case "delta": if f.isWhole { (f.text, f.isWhole) = ("", false); f.part += 1 }; f.text += e.text ?? ""
      case "assistant": (f.isWhole, f.isRead) = (true, false)
      case "user", "result": f.isRead = false
      default: return
      }
      f.n += 1
      flows[s] = f
    }
  }
  /// it shall stop what it does
  public func interrupt(_ s: String) async throws { try await line.stop(turn: lock.withLock { flows[s]?.turn } ?? "", session: s) }

  // ── a card ──
  /// what the person said so far to the questions of a cat, by the card's id
  private var said: [String: [String]] = [:]
  private func card(_ s: String) -> (WireApproval, [String])? { lock.withLock { house.asks.filter { $0.session == s }.min { ($0.at, $0.id) < ($1.at, $1.id) }.map { ($0, said[$0.id] ?? []) } } }
  public func menu(_ s: String) async throws -> WireMenu? {
    card(s).map { CatHouse.menu($0, said: $1, own: Called.ownWords) }
  }
  private func approve(_ id: String, allow: Bool, always: Bool, reason: String?) async throws {
    try await line.approve(id, allow: allow, always: always, reason: reason)
    lock.withLock { house.asks.removeAll { $0.id == id }; said[id] = nil }
    await publish()
    want([.asks])
  }
  public func choose(_ s: String, option: Int?, text: String?, cancel: Bool) async throws {
    guard let (a, had) = card(s) else { throw PurrError.late }
    if let q = Transcript.question(a.id, a.tool, a.input, at: .now, after: had.count, own: { _ in "" }) {
      // a cat's own questions go one after the other. All that was said goes back together, as the reason of a no: that is what the cat reads
      guard !cancel, let option else { return try await approve(a.id, allow: false, always: false, reason: had.isEmpty ? Transcript.unanswered : Transcript.answers(had + [Transcript.restOpen])) }
      let all = had + [Transcript.reply(q, option, text)]
      if Transcript.question(a.id, a.tool, a.input, at: .now, after: all.count, own: { _ in "" }) != nil { lock.withLock { said[a.id] = all }; return }
      return try await approve(a.id, allow: false, always: false, reason: Transcript.answers(all))
    }
    let why = text.map { "\(Transcript.refused): \($0)" }
    try await approve(a.id, allow: !cancel && (option == 1 || option == 2), always: option == 2, reason: option == 4 ? why : nil)
  }

  // ── which model answers ──
  public func model(_ s: String) async throws -> WireChoice { let (cwd, id) = try chat(s); return try await line.choice(cwd, id) }
  /// nil: again what it would be by itself
  public func choose(model: String?, for s: String) async throws -> WireChoice { let (cwd, id) = try chat(s); return try await line.choose(model, cwd, id) }
  private func chat(_ s: String) throws -> (cwd: String, session: String?) {
    guard let b = body(s), b.space != CatHouse.rooms else { throw PurrError(status: 410, message: PurrError.gone) }
    return (b.cwd, b.changed == 0 ? nil : b.id)
  }

  // ── a new chat ──
  public func folders(of space: String) async throws -> [Folder] {
    let all = lock.withLock { herd.values.filter { $0.space == space } }
    func used(_ cwd: String) -> Double { all.filter { $0.cwd == cwd }.map(\.changed).max() ?? 0 }
    let cats = lock.withLock { house.cats.filter { $0.space == space } }
    if !cats.isEmpty { return cats.map { Folder(path: $0.cwd, used: used($0.cwd), name: $0.name) } }
    return Set(all.map(\.cwd)).map { c in Folder(path: c, used: used(c), name: all.first { $0.cwd == c }?.name ?? "") }.sorted { ($1.used, $0.path) < ($0.used, $1.path) }
  }
  /// an empty chat. The server hears of it with its first words
  public func open(_ f: Folder, of space: String) async throws -> Body {
    let id = "new-" + UUID().uuidString.prefix(8).lowercased()
    lock.withLock {
      let w = house.cats.first { $0.space == space && $0.cwd == f.path } ?? CatHouse.Whose(space: space, place: space, bot: nil, team: space, cwd: f.path, name: f.name)
      house.drafts.append(CatHouse.Draft(id: id, whose: w))
    }
    await publish()
    guard let b = body(id) else { throw PurrError(status: 404, message: PurrError.noPlace) }
    return b
  }

  // ── tasks ──
  /// soul: the cat it is for
  public func give(_ title: String, _ detail: String, to soul: String, runs: Bool) async throws {
    guard let c = lock.withLock({ house.cats.first { Soul.key($0.cwd) == soul } }), let bot = c.bot else { throw PurrError(status: 404, message: PurrError.noPlace) }
    _ = try await line.newTask(team: c.space, bot: bot, title: title, detail: detail, run: runs)
    want([.tasks, .works])
  }
  public func runTask(_ id: String) async throws { try await line.runTask(id); want([.tasks, .works]) }
}
