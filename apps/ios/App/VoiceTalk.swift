import AVFoundation
import OracleCore
import OracleKit
import Speech
import SwiftUI

/// Talking instead of typing: what you say becomes words, goes out when you pause, and the answer is read to you; then it listens again.
/// The words are made by the device's own recognizer. A yes to a tool is never taken by voice: that is a tap on the card.
@MainActor @Observable final class VoiceTalk {
  enum Phase: Equatable { case starting, listens, thinks, speaks, asks, rests, refused(String) }
  private(set) var phase = Phase.starting
  /// what was heard so far, or what is being read
  private(set) var words = ""
  private(set) var loud: Double = 0
  /// false: Apple's server turns the voice into words, because this device has no model for the language
  private(set) var isLocal = true

  /// the card it stands in, and what that one asks
  let card: Watch
  @ObservationIgnored private let reach: any Reaching
  /// whom one talks to: another one in the same card ends it
  @ObservationIgnored private let who: String
  @ObservationIgnored private let engine = AVAudioEngine()
  @ObservationIgnored private let reader = Reader()
  @ObservationIgnored private var request: SFSpeechAudioBufferRecognitionRequest?
  @ObservationIgnored private var task: SFSpeechRecognitionTask?
  @ObservationIgnored private var loop: Task<Void, Never>?
  @ObservationIgnored private var watch: Task<Void, Never>?
  @ObservationIgnored private var heard = Date.now
  /// The device says that it can do the language by itself, and fails: its model is not there (any more). From then on Apple's server
  @ObservationIgnored private var localFails = false
  /// rounds that failed one after the other, without a word heard
  @ObservationIgnored private var fails = 0
  @ObservationIgnored private var wasHeard = false
  /// the microphone is on its way into the request
  @ObservationIgnored private var taps = false
  /// a pause this long ends what one says
  static let pause = 1.6
  private var locale: String { Prefs.shared.lang == .th ? "th-TH" : "en-US" }

  init(_ card: Watch, _ reach: any Reaching) { (self.card, self.reach, who) = (card, reach, card.seat) }

  func begin() {
    guard loop == nil else { return }
    loop = Task { [weak self] in await self?.run() }
    // another chat, or another app: nobody listens behind one's back
    watch = Task { [weak self] in
      while !Task.isCancelled {
        try? await Task.sleep(for: .milliseconds(300))
        guard let self else { return }
        if self.card.stand != .open || self.card.seat != self.who || UIApplication.shared.applicationState == .background { VoiceDoor.shared.close(); return }
      }
    }
  }
  func end() {
    loop?.cancel(); loop = nil; watch?.cancel(); watch = nil
    stopListening(); reader.stop()
    try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
  }
  /// the big button: stops the reading and listens, sends now, or rests and goes on
  func tap() {
    switch phase {
    case .speaks: reader.stop()
    case .listens: if words.isEmpty { phase = .rests; stopListening() } else { heard = .distantPast }
    case .rests: phase = .starting
    default: break
    }
  }

  private func run() async {
    let speech = await withCheckedContinuation { k in SFSpeechRecognizer.requestAuthorization { @Sendable in k.resume(returning: $0) } }
    guard speech == .authorized else { phase = .refused(L("ยังไม่ได้อนุญาตให้แปลงเสียงเป็นข้อความ", "Turning speech into words is not allowed yet")); return }
    guard await AVAudioApplication.requestRecordPermission() else { phase = .refused(L("ยังใช้ไมค์ไม่ได้", "The microphone is not allowed yet")); return }
    do {
      let s = AVAudioSession.sharedInstance()
      try s.setCategory(.playAndRecord, mode: .voiceChat, options: [.defaultToSpeaker, .allowBluetoothHFP]); try s.setActive(true)
    } catch { phase = .refused(L("ใช้เสียงไม่ได้ตอนนี้ อาจมีแอปอื่นใช้อยู่", "Sound is not free now. Another app may be using it")); return }
    while !Task.isCancelled {
      if phase == .rests { try? await Task.sleep(for: .milliseconds(150)); continue }
      guard let said = await listen() else { continue }
      if Task.isCancelled { return }
      await answer(to: said)
    }
  }

  /// nil: nothing was said, or it rests
  private func listen() async -> String? {
    if let s = Self.script { return await hear(s) }
    guard let r = SFSpeechRecognizer(locale: Locale(identifier: locale)), r.isAvailable else {
      phase = .refused(L("เครื่องนี้แปลงเสียงภาษานี้ไม่ได้ตอนนี้", "This device cannot turn this language into words now")); loop?.cancel(); return nil
    }
    let q = SFSpeechAudioBufferRecognitionRequest()
    q.shouldReportPartialResults = true; q.addsPunctuation = true
    isLocal = r.supportsOnDeviceRecognition && !localFails; q.requiresOnDeviceRecognition = isLocal
    words = ""; heard = .now; request = q
    var isOver = false, trouble: NSError?
    task = r.recognitionTask(with: q) { @Sendable [weak self] got, error in
      let text = got?.bestTranscription.formattedString, ends = error != nil || got?.isFinal == true
      Task { @MainActor in
        guard let self, self.request === q else { return }
        if let text, !text.isEmpty, text != self.words { self.words = text; self.heard = .now }
        if ends { isOver = true; trouble = error as NSError? }
      }
    }
    if let f = Self.tape { if wasHeard { phase = .rests; return nil }; play(f, into: q) } else {
    // asking for the node of a microphone that is not there ends the app
    guard AVAudioSession.sharedInstance().isInputAvailable else { phase = .refused(L("ไม่เจอไมค์", "No microphone here")); loop?.cancel(); return nil }
    let input = engine.inputNode, format = input.outputFormat(forBus: 0)
    guard format.sampleRate > 0 else { phase = .refused(L("ไม่เจอไมค์", "No microphone here")); loop?.cancel(); return nil }
    input.installTap(onBus: 0, bufferSize: 2048, format: format) { @Sendable [weak self] b, _ in
      q.append(b)
      let n = Int(b.frameLength); guard n > 0, let d = b.floatChannelData?[0] else { return }
      var sum: Float = 0; for i in 0..<n { sum += d[i] * d[i] }
      let level = min(1, Double((sum / Float(n)).squareRoot()) * 9)
      Task { @MainActor in self?.loud = level }
    }
    taps = true
    do { engine.prepare(); try engine.start() } catch { phase = .refused(L("เปิดไมค์ไม่ได้", "The microphone did not start")); loop?.cancel(); return nil }
    }
    phase = .listens
    // it ends with a pause after words. The recognizer itself gives up after about a minute of silence: then a new one begins
    while !Task.isCancelled, phase == .listens, !isOver, words.isEmpty || heard.timeIntervalSinceNow > -Self.pause { try? await Task.sleep(for: .milliseconds(80)) }
    // the last word is often still on its way: the recognizer is told that this was all, and given a moment for it
    if phase == .listens, !isOver, !words.isEmpty { q.endAudio(); let since = Date.now; while !isOver, since.timeIntervalSinceNow > -1.5 { try? await Task.sleep(for: .milliseconds(50)) } }
    let said = words.trimmingCharacters(in: .whitespacesAndNewlines), rests = phase == .rests
    stopListening()
    if said.isEmpty, isOver, !rests, !Task.isCancelled {
      // (kAFAssistantErrorDomain 1110: nobody said anything. That is no failure)
      if let t = trouble, t.code != 1110 {
        print("VOICE \(isLocal ? "device" : "server") \(t.domain) \(t.code) \(t.localizedDescription)")
        if isLocal { localFails = true } else { fails += 1 }
        if fails >= 3 { phase = .refused(L("แปลงเสียงเป็นข้อความไม่ได้ตอนนี้ ดูว่าต่อเน็ตอยู่ และเปิด Siri กับการป้อนตามคำบอกไว้", "Speech cannot be turned into words now. Check the network, and that Siri and dictation are on")); loop?.cancel(); return nil }
      }
      try? await Task.sleep(for: .milliseconds(400))
    } else if !said.isEmpty { fails = 0 }
    if !said.isEmpty { wasHeard = true }
    return said.isEmpty || rests || Task.isCancelled ? nil : said
  }
  /// For a check: PURRCLAWS_VOICE names a sound file that is heard in the place of the microphone, once; or, with "say:" before them, the words themselves, where a simulator
  /// has no recognizer
  private static let given = ProcessInfo.processInfo.environment["PURRCLAWS_VOICE"]
  private static let script = given.flatMap { $0.hasPrefix("say:") ? String($0.dropFirst(4)) : nil }
  private static let tape = given.flatMap { try? AVAudioFile(forReading: URL(fileURLWithPath: $0)) }
  private func hear(_ s: String) async -> String? {
    if wasHeard { phase = .rests; return nil }
    (words, phase, wasHeard) = ("", .listens, true)
    try? await Task.sleep(for: .seconds(1.5))
    for i in stride(from: 0, through: s.count, by: 3) { words = String(s.prefix(i)); loud = .random(in: 0.2...0.8); try? await Task.sleep(for: .milliseconds(110)) }
    (words, loud) = (s, 0)
    try? await Task.sleep(for: .seconds(Self.pause))
    return s
  }
  private func play(_ f: AVAudioFile, into q: SFSpeechAudioBufferRecognitionRequest) {
    f.framePosition = 0
    Task { while request === q, let b = AVAudioPCMBuffer(pcmFormat: f.processingFormat, frameCapacity: 4096), (try? f.read(into: b)) != nil, b.frameLength > 0 { q.append(b); loud = 0.5; try? await Task.sleep(for: .seconds(Double(b.frameLength) / f.processingFormat.sampleRate)) }; loud = 0 }
  }
  private func stopListening() {
    if taps { taps = false; engine.stop(); engine.inputNode.removeTap(onBus: 0) }
    request?.endAudio(); request = nil
    task?.cancel(); task = nil
    loud = 0
  }

  private func answer(to said: String) async {
    let w = card, before = Set(w.lines.map(\.id))
    phase = .thinks
    w.says(said, reach)
    // until it has answered, or could not. A card waits for a finger, and says so once
    var toldOfCard = false, idle = 0
    while !Task.isCancelled {
      try? await Task.sleep(for: .milliseconds(200))
      if w.asks != nil {
        phase = .asks
        if !toldOfCard { toldOfCard = true; await reader.read(L("มีเรื่องให้อนุญาต แตะที่การ์ดก่อนนะ", "Something needs your permission. Tap the card."), locale) }
        idle = 0
        continue
      }
      if phase == .asks { phase = .thinks; toldOfCard = false }
      if w.problem != nil { break }
      // (its last words are read a moment after it has stopped)
      idle = w.isSending || w.session.map(Mood.init) == .works || w.session.map(Mood.init) == .needs ? 0 : idle + 1
      if idle >= 5 { break }
    }
    guard !Task.isCancelled else { return }
    let new = w.lines.filter { !before.contains($0.id) && $0.author == .oracle }.map { $0.failure.map { Say.problem($0.detail) } ?? Self.aloud($0.text) }.filter { !$0.isEmpty }
    let text = w.problem ?? (new.isEmpty ? L("ไม่มีคำตอบกลับมา", "No answer came back") : new.joined(separator: "\n"))
    words = text; phase = .speaks
    await reader.read(text, locale)
    words = ""
  }

  /// what one can listen to: no code, no marks, no addresses, and not a whole page
  static func aloud(_ s: String) -> String {
    var t = s.replacingOccurrences(of: #"(?s)```.*?```"#, with: L(" มีโค้ดอยู่ในแชต ", " There is code in the chat. "), options: .regularExpression)
    t = t.replacingOccurrences(of: #"\[([^\]]+)\]\([^)]+\)"#, with: "$1", options: .regularExpression)
    t = t.replacingOccurrences(of: #"https?://\S+"#, with: L("ลิงก์", "a link"), options: .regularExpression)
    t = t.replacingOccurrences(of: #"(?m)^\s*([#>|*+-]+|\d+\.)\s*"#, with: "", options: .regularExpression)
    t = t.replacingOccurrences(of: #"[*_`~|]"#, with: "", options: .regularExpression).trimmingCharacters(in: .whitespacesAndNewlines)
    return t.count > 900 ? String(t.prefix(900)) + L(" … ที่เหลืออ่านในแชตได้", " … The rest is in the chat.") : t
  }
}

/// The one talk there is. It lives here and not in a view: the text field is made anew when the first message comes into an empty chat
@MainActor @Observable final class VoiceDoor {
  static let shared = VoiceDoor()
  private(set) var talk: VoiceTalk?
  func open(_ card: Watch, _ reach: any Reaching) { close(); talk = VoiceTalk(card, reach); talk?.begin() }
  /// the talk in this card
  func at(_ card: Watch) -> VoiceTalk? { talk.flatMap { $0.card === card ? $0 : nil } }
  func close() { talk?.end(); talk = nil }
}

/// reads a text aloud and returns when it is through, or was stopped
@MainActor private final class Reader: NSObject, AVSpeechSynthesizerDelegate {
  private let voice = AVSpeechSynthesizer()
  private var done: CheckedContinuation<Void, Never>?
  override init() { super.init(); voice.delegate = self }
  func read(_ s: String, _ locale: String) async {
    guard !s.isEmpty else { return }
    stop()
    let u = AVSpeechUtterance(string: s)
    // the best voice there is for the language: people download better ones in iOS's settings
    u.voice = AVSpeechSynthesisVoice.speechVoices().filter { $0.language == locale }.max { $0.quality.rawValue < $1.quality.rawValue } ?? AVSpeechSynthesisVoice(language: locale)
    await withTaskCancellationHandler {
      await withCheckedContinuation { k in done = k; voice.speak(u) }
    } onCancel: { Task { @MainActor in self.stop() } }
  }
  func stop() { if voice.isSpeaking { voice.stopSpeaking(at: .immediate) }; end() }
  private func end() { done?.resume(); done = nil }
  nonisolated func speechSynthesizer(_ s: AVSpeechSynthesizer, didFinish u: AVSpeechUtterance) { Task { @MainActor in self.end() } }
}

/// It takes the place of the text field, so the chat and its cards stay in sight and can be tapped
struct VoiceBar: View {
  let name: String, tint: Color, v: VoiceTalk
  var body: some View {
    HStack(spacing: 14) {
      Button { v.tap() } label: {
        Image(systemName: symbol).font(.system(size: 22, weight: .semibold)).foregroundStyle(T.onText).frame(width: 60, height: 60).background(T.text, in: .circle)
          .background { Circle().fill(tint.opacity(0.35)).scaleEffect(1 + (v.phase == .listens ? v.loud * 0.5 : 0)).animation(.easeOut(duration: 0.12), value: v.loud) }
          .overlay { if v.phase == .thinks || v.phase == .starting { SpinArc(T.works, width: 3, part: 0.6, seconds: 1.4).padding(-5) } }.contentShape(Circle())
      }.buttonStyle(.plain).accessibilityLabel(state)
      VStack(alignment: .leading, spacing: 2) {
        Txt(state, .row, T.text).fixedSize(horizontal: false, vertical: true)
        if !v.words.isEmpty { Txt(v.words, .body, T.text2).lineLimit(3) }
        else if v.phase == .listens { Txt(v.isLocal ? L("หยุดพูดครู่หนึ่งแล้วจะส่งเอง", "It goes out when you pause") : L("หยุดพูดแล้วส่งเอง · Apple ช่วยแปลงเสียง", "It goes out when you pause · Apple's server hears it"), .small, T.text2) }
        if case .refused = v.phase { Button(L("เปิดตั้งค่า", "Open Settings")) { if let u = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(u) } }.buttonStyle(Pill(height: 36)).padding(.top, 4) }
      }.frame(maxWidth: .infinity, alignment: .leading)
      Button { VoiceDoor.shared.close() } label: { Image(systemName: "keyboard").font(.system(size: 16, weight: .medium)).foregroundStyle(T.text).frame(width: 44, height: 44).background(T.ink(0.08), in: .circle).contentShape(Circle()) }
        .buttonStyle(.plain).accessibilityLabel(L("กลับไปพิมพ์", "Back to typing"))
    }.padding(.horizontal, 16).padding(.vertical, 12)
  }
  private var symbol: String {
    switch v.phase {
    case .listens: v.words.isEmpty ? "waveform" : "arrow.up"
    case .speaks: "stop.fill"
    case .asks: "hand.raised.fill"
    case .rests, .refused: "mic.fill"
    case .starting, .thinks: "ellipsis"
    }
  }
  private var state: String {
    switch v.phase {
    case .starting: L("กำลังเปิดไมค์", "Starting")
    case .listens: L("พูดได้เลย", "Go ahead, I am listening")
    case .thinks: L("\(name) กำลังคิด", "\(name) is thinking")
    case .speaks: L("\(name) ตอบ · แตะเพื่อหยุดฟัง", "\(name) answers · tap to stop")
    case .asks: L("แตะที่การ์ดด้านบนก่อน", "Tap the card above first")
    case .rests: L("พักอยู่ · แตะเพื่อพูดต่อ", "Resting · tap to go on")
    case .refused(let why): why
    }
  }
}
