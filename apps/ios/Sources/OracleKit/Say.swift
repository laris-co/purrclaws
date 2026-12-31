import Foundation
import OracleCore

/// the app's own sentences, the same in all three: states, steps, failures, times. Plain words, and what to do next.
@MainActor public enum Say {
  // ── time ──
  /// 0:42 · 12:05 · 1:02:07
  public static func clock(_ seconds: TimeInterval) -> String {
    let s = max(0, Int(seconds))
    return s >= 3600 ? String(format: "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60) : String(format: "%d:%02d", s / 60, s % 60)
  }
  /// 29 วินาที · 3 นาที
  public static func took(_ seconds: TimeInterval) -> String {
    let s = max(1, Int(seconds.rounded()))
    if s < 60 { return L("\(s) วินาที", "\(s) s") }
    if s < 3600 { return L("\(s / 60) นาที", "\(s / 60) min") }
    return L("\(s / 3600) ชม. \(s / 60 % 60) นาที", "\(s / 3600) h \(s / 60 % 60) min")
  }
  private static func format(_ f: String, _ d: Date) -> String {
    let x = DateFormatter()
    x.calendar = Calendar(identifier: .gregorian)
    x.locale = Locale(identifier: Prefs.shared.lang == .th ? "th_TH" : "en_GB")
    x.dateFormat = f
    return x.string(from: d)
  }
  /// for a line in a chat: วันนี้ 14:05 · เมื่อวาน 09:12 · 21 ธ.ค. 18:30
  public static func hour(_ d: Date) -> String { format("HH:mm", d) }
  public static func day(_ d: Date) -> String {
    let cal = Calendar.current
    let hour = format("HH:mm", d)
    if cal.isDateInToday(d) { return L("วันนี้ ", "Today ") + hour }
    if cal.isDateInYesterday(d) { return L("เมื่อวาน ", "Yesterday ") + hour }
    return format("d MMM", d) + " " + hour
  }

  // ── what an oracle does ──
  public struct Tool { public var now: String; public var done: String; public var symbol: String }
  /// "กำลังรัน", "รัน" and an SF Symbol
  public static func tool(_ name: String?) -> Tool {
    switch name ?? "" {
    case "Bash": return Tool(now: L("กำลังรัน", "Running"), done: L("รัน", "Ran"), symbol: "terminal")
    case "Read": return Tool(now: L("กำลังอ่าน", "Reading"), done: L("อ่าน", "Read"), symbol: "doc.text")
    case "Edit", "MultiEdit", "NotebookEdit": return Tool(now: L("กำลังแก้", "Editing"), done: L("แก้", "Edited"), symbol: "pencil")
    case "Write": return Tool(now: L("กำลังเขียน", "Writing"), done: L("เขียน", "Wrote"), symbol: "square.and.pencil")
    case "Grep", "Glob", "ToolSearch": return Tool(now: L("กำลังค้น", "Searching"), done: L("ค้น", "Searched"), symbol: "magnifyingglass")
    case "WebFetch", "WebSearch": return Tool(now: L("กำลังดูเว็บ", "Browsing"), done: L("ดูเว็บ", "Browsed"), symbol: "globe")
    case "Task", "Agent", "Workflow": return Tool(now: L("กำลังให้ผู้ช่วยทำ", "A helper works on"), done: L("ให้ผู้ช่วยทำ", "Had a helper do"), symbol: "person.2")
    case "AskUserQuestion": return Tool(now: L("กำลังถามคุณ", "Asking you"), done: L("ถามคุณ", "Asked you"), symbol: "questionmark.bubble")
    case "Skill": return Tool(now: L("กำลังใช้ทักษะ", "Using skill"), done: L("ใช้ทักษะ", "Used skill"), symbol: "sparkles")
    case let n where n.hasPrefix("mcp__"):
      let server = n.split(separator: "_", omittingEmptySubsequences: true).dropFirst().first.map(String.init) ?? "MCP"
      return Tool(now: L("กำลังใช้ \(server)", "Using \(server)"), done: L("ใช้ \(server)", "Used \(server)"), symbol: "puzzlepiece.extension")
    case let n: return Tool(now: L("กำลังใช้ \(n)", "Using \(n)"), done: L("ใช้ \(n)", "Used \(n)"), symbol: "wrench.and.screwdriver")
    }
  }
  /// one line of the opened steps: words and a symbol
  public static func step(_ s: Step) -> (text: String, symbol: String) {
    switch s.kind {
    case .think: return (L("คิด", "Thought"), "brain")
    case .say: return (Transcript.oneLine(Transcript.plain(s.text ?? "")), "text.bubble")
    case .tool:
      if s.state == .denied { return (L("ไม่อนุญาต: ", "Not allowed: ") + wanted(s), "hand.raised") }
      let t = tool(s.tool)
      return ([s.state == .running ? t.now : t.done, s.detail ?? ""].filter { !$0.isEmpty }.joined(separator: " "), t.symbol)
    }
  }
  /// the heading over what came back from a step; `result` is the look's own word for it
  public static func outcome(_ s: Step, _ result: String) -> String {
    switch s.state { case .failed: L("ผิดพลาด", "Error"); case .denied: L("oracle ได้คำตอบว่า", "What the oracle was told"); default: result }
  }
  /// what it asked to do, without a word that says it was done
  private static func wanted(_ s: Step) -> String {
    let tool = s.tool ?? "", name = tool.hasPrefix("mcp__") ? tool.components(separatedBy: "__").dropFirst().joined(separator: " ") : tool
    return [name == "Bash" && s.detail != nil ? "" : name, s.detail ?? ""].filter { !$0.isEmpty }.joined(separator: " ")
  }
  /// the folded line over an answer: "ทำงาน 29 วินาที · 6 ขั้น" (the time only when it is known). What was not allowed is no fault, so it
  /// stands here and not under `failedSteps`
  public static func folded(_ m: Message) -> String {
    let n = m.steps.count, no = m.steps.filter { $0.state == .denied }.count
    let steps = L("\(n) ขั้น", n == 1 ? "1 step" : "\(n) steps") + (no == 0 ? "" : L(" · ไม่อนุญาต \(no)", " · \(no) not allowed"))
    return m.took.map { L("ทำงาน \(took($0)) · \(steps)", "Worked \(took($0)) · \(steps)") } ?? L("ทำงาน \(steps)", steps)
  }
  public static func failedSteps(_ m: Message) -> String? {
    let n = m.steps.filter { $0.state == .failed }.count
    return n == 0 ? nil : L("\(n) ผิดพลาด", "\(n) failed")
  }

  // ── a row of the list ──
  public enum Tone: Sendable { case needs, failed, working, draft, plain }
  /// The button for "and do not ask again". purrclaws remembers the tool by its name and nothing else: a yes to one command is
  /// from then on a yes to every command. So the words say what is let through, and never only "allow this for the chat".
  public static func always(_ a: Ask, short: Bool = false) -> String {
    guard case .approval(let tool, _, _, _) = a.kind else { return "" }
    let here = a.job != nil ? L("ในงานนี้", "in this task") : a.from != nil ? L("ในกลุ่มนี้", "in this group") : L("ในแชตนี้", "in this chat")
    switch tool {
    case "Bash": return short ? L("อนุญาตทุกคำสั่ง", "Allow all commands") : L("อนุญาตทุกคำสั่ง\(here)", "Allow every command \(here)")
    case "Edit", "MultiEdit", "NotebookEdit": return short ? L("ให้แก้ไฟล์ทุกครั้ง", "Allow all edits") : L("ให้แก้ไฟล์ได้ทุกครั้ง\(here)", "Allow every edit \(here)")
    case "Write": return short ? L("ให้เขียนไฟล์ทุกครั้ง", "Allow all writes") : L("ให้เขียนไฟล์ได้ทุกครั้ง\(here)", "Allow every file it writes \(here)")
    default: return short ? L("อนุญาตทุกครั้ง", "Allow every time") : L("ให้ใช้ \(toolName(tool)) ได้ทุกครั้ง\(here)", "Allow \(toolName(tool)) every time \(here)")
    }
  }
  /// the words over a part of a request; the command and the file need none
  public static func part(_ kind: AskPart.Kind) -> String? {
    switch kind {
    case .main, .file: return nil
    case .before: return L("เดิม", "Before")
    case .after: return L("แก้เป็น", "After")
    case .removed: return L("ลบออก", "Removed")
    case .content: return L("เนื้อหา", "Content")
    case .more: return L("และตั้งค่าไว้ว่า", "Also set")
    }
  }
  /// a file without the chat's folder, which the card names already; one outside of it with its whole path
  public static func path(_ p: String, in folder: String?) -> String {
    if let folder, !folder.isEmpty, p.hasPrefix(folder + "/") { return String(p.dropFirst(folder.count + 1)) }
    return (p as NSString).abbreviatingWithTildeInPath
  }
  /// the title of an approval card: "Homekeeper ขอรันคำสั่งนี้"
  public static func askTitle(_ tool: String, _ name: String) -> String {
    switch tool {
    case "Bash": return L("\(name) ขอรันคำสั่งนี้", "\(name) wants to run this")
    case "Edit", "MultiEdit", "NotebookEdit", "Write": return L("\(name) ขอแก้ไฟล์นี้", "\(name) wants to change this file")
    default: return L("\(name) ขอใช้ \(toolName(tool))", "\(name) wants to use \(toolName(tool))")
    }
  }
  /// "mcp__shop__stock_low" reads "stock low (shop)"
  public static func toolName(_ tool: String) -> String {
    let p = tool.components(separatedBy: "__")
    guard p.count > 2, p[0] == "mcp" else { return tool }
    return p.dropFirst(2).joined(separator: " ").replacingOccurrences(of: "_", with: " ") + " (\(p[1]))"
  }

  // ── when something did not work ──

  // ── when something did not work ──
  /// What the app or the server calls it, in words for a person, with what to do about it. What nobody here knows is told as the server says it
  public static func problem(_ s: String) -> String {
    switch s {
    case PurrError.noConnection.message: L("ต่อเซิร์ฟเวอร์ไม่ติด ดูในแชตก่อนส่งซ้ำ อาจไปถึงแล้ว", "No connection to the server. Look into the chat before you send it again: it may have arrived.")
    case PurrError.unpaired: L("เซิร์ฟเวอร์ไม่รู้จักเครื่องนี้ สั่ง purrclaws pair บนนั้น แล้วใส่ลิงก์ที่ได้ในตั้งค่า", "The server does not know this device. Run purrclaws pair there, and open the link it gives you.")
    case PurrError.shut: L("เครื่องเปิดอยู่ แต่ purrclaws บนนั้นยังไม่ทำงาน", "The computer is on, but purrclaws does not run there.")
    case PurrError.gone: L("แชตนี้ไม่อยู่แล้ว", "This chat is not there any more.")
    case PurrError.noPlace: L("ไม่มีแหมวตัวนี้ในทีมแล้ว เลือกใหม่", "This cat is not in the team any more. Choose another one.")
    case PurrError.asks: L("กำลังถามคุณอยู่ ตอบก่อน แล้วค่อยส่ง", "It is asking you something. Answer that first, then send this.")
    case PurrError.late.message: L("ตอบไปแล้ว หรือรอนานเกินไป คำตอบนี้ไม่มีผลอะไร", "It was answered already, or it waited too long. This answer changed nothing.")
    case PurrError.another.message: L("ตอนนี้ถามเรื่องอื่นแล้ว คำตอบนี้ยังไม่ได้ส่ง อ่านคำถามใหม่ก่อน", "It asks something else by now. Your answer was not sent. Read the new question first.")
    case PurrError.unreadable.message: L("อ่านไฟล์นั้นไม่ได้ ลองเลือกใหม่", "That file could not be read. Try choosing it again.")
    case PurrError.tooMany.message: L("ข้อความหนึ่งแนบได้ไม่เกิน 10 ไฟล์ ที่เหลือส่งในข้อความถัดไป", "One message takes up to 10 files. Send the rest with the next one.")
    case PurrError.tooLarge.message: L("ไฟล์นั้นใหญ่เกินไป ส่งได้ไม่เกิน 20 MB", "That file is too large. One may have up to 20 MB.")
    default: s
    }
  }
  /// why a turn gave no answer
  public static func failure(_ f: Failure) -> String {
    switch f.kind {
    case .limit: L("โควตาของโมเดลหมด", "The model's limit is reached") + " · " + (f.resets.map { L("ใช้ได้อีกครั้ง \($0)", "opens again \($0)") } ?? L("ลองใหม่ภายหลัง", "try again later"))
    case .stopped: L("คุณหยุดไว้ ส่งข้อความใหม่เพื่อทำต่อ", "You stopped this. Send a message to go on.")
    default: f.detail.isEmpty ? L("ตอบไม่สำเร็จ ลองส่งใหม่", "No answer came. Send it again.") : f.detail
    }
  }
  /// a line in a chat that nobody said
  public static func note(_ m: Message) -> String {
    switch m.text {
    case "stopped": return L("คุณหยุดคำตอบนี้", "You stopped this answer")
    case "no answer": return m.name.map { L("\($0) ไม่ได้ตอบ", "\($0) did not answer") } ?? L("ไม่ได้ตอบ", "No answer")
    case "cut": return L("เก่ากว่านี้ยังไม่ได้โหลด", "What came before is not loaded")
    case "gap": return L("ข้ามช่วงกลางที่ยาวมากไป", "A long part in between is left out")
    case "summary": return L("ย่อบทสนทนาก่อนหน้านี้แล้ว คุยต่อได้เลย", "The older part was summarised. Carry on.")
    default: return m.text
    }
  }

  // ── small things ──
  /// "claude-opus-5-6" as people say it
  public static func model(_ id: String?) -> String {
    guard let id else { return L("ค่าเริ่มต้น", "Default") }
    // "zai/glm-5.4": the maker is no part of the name, and GLM is written large
    if let n = id.split(separator: "/").last, n.hasPrefix("glm") { return n.replacingOccurrences(of: "glm", with: "GLM") }
    let p = id.replacingOccurrences(of: "claude-", with: "").split(separator: "-").map(String.init)
    guard let n = p.first else { return id }
    let v = p.dropFirst().prefix { Int($0) != nil && $0.count < 4 }.joined(separator: ".")
    return (n.prefix(1).uppercased() + n.dropFirst()) + (v.isEmpty ? "" : " " + v)
  }
}

extension Failure {
  /// a limit whose day has passed: it is open again
  public var isOver: Bool { kind == .limit && (time.map { $0.date < .now } ?? false) }
  /// when a limit opens again; nil when that is not known or has passed
  public var resetDate: Date? { time.flatMap { $0.date > .now ? $0.date : nil } }
  /// "Dec 28 at 2am", "2:30pm" as a date
  private var time: (date: Date, dated: Bool)? {
    guard let r = resets?.replacingOccurrences(of: " at ", with: " ") else { return nil }
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    for (pattern, dated) in [("MMM d h:mma", true), ("MMM d ha", true), ("MMM d", true), ("h:mma", false), ("ha", false)] {
      f.dateFormat = pattern
      guard let d = f.date(from: r) else { continue }
      let cal = Calendar(identifier: .gregorian)
      var c = cal.dateComponents([.month, .day, .hour, .minute], from: d)
      let today = cal.dateComponents([.year, .month, .day], from: .now)
      c.year = today.year
      if !dated { c.month = today.month; c.day = today.day }
      guard let out = cal.date(from: c) else { return nil }
      if !dated { return (out > .now ? out : cal.date(byAdding: .day, value: 1, to: out) ?? out, false) }
      // a day long ago is next year's ("Jan 2" read in December); a few weeks ago is over
      return (out.timeIntervalSinceNow < -180 * 86400 ? cal.date(byAdding: .year, value: 1, to: out) ?? out : out, true)
    }
    return nil
  }
}
