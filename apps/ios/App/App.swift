import OracleCore
import OracleKit
import SwiftUI

/// purrclaws on an iPad and an iPhone: who is in each team, what they do, and one of them open beside it. The pages come from Oracle Desk
/// (Desk/, see README.md); what they ask for comes from a purrclaws server (Sources/OracleCore/Reach/PurrReach.swift)
@main struct PurrclawsApp: App {
  @UIApplicationDelegateAdaptor(KitDelegate.self) private var delegate
  init() { Boot.begin("desk", places: true, chats: false) }
  var body: some Scene {
    WindowGroup { Doorway(.purrclaws) { _ in Root() } }
      .commands {
        CommandGroup(replacing: .newItem) { Button(L("แชตใหม่…", "New chat…")) { Root.shown?.start() }.keyboardShortcut("n"); Button(L("หาแมว…", "Find a cat…")) { if let d = Root.shown { if d.seek == nil { d.seeks() } else { d.seek = nil } } }.keyboardShortcut("k") }
        CommandGroup(replacing: .toolbar) { if let d = Root.shown { PageKeys(desk: d) } }
      }
  }
}

/// everything there is, or a new chat over it
struct Root: View {
  /// the one the menu bar and a stage act on
  static weak var shown: Desk?
  @State private var desk = Desk(Boot.shared.reach!, remembers: !Boot.shared.isStage && !Boot.shared.isDemo)
  @Environment(\.scenePhase) private var phase
  @Environment(\.horizontalSizeClass) private var room
  var body: some View {
    let trouble = LineTrouble.now(Boot.shared.store)
    ZStack {
      Overview(desk: desk) { VStack(spacing: 0) { Bar(desk: desk); if let trouble { Line(t: trouble) } } }.opacity(desk.opener == nil ? 1 : 0).allowsHitTesting(desk.opener == nil).accessibilityHidden(desk.opener != nil)
        // (a keyboard makes the sidebar shorter, not the page)
        .ignoresSafeArea(.keyboard)
      if let o = desk.opener { NewSession(desk: desk, o: o).transition(.opacity) }
      Sides(desk: desk).opacity(desk.opener == nil ? 1 : 0).allowsHitTesting(desk.opener == nil).ignoresSafeArea(.keyboard)
      Corner(desk: desk).opacity(desk.opener == nil ? 1 : 0).allowsHitTesting(desk.opener == nil)
      Idea(desk: desk)
      Turner(desk: desk)
      if let s = desk.seek { Finder(desk: desk, seek: s).transition(.opacity) }
      MenuLayer(desk: desk)
      Zones(desk: desk).ignoresSafeArea(.keyboard)
      ToldBar(desk: desk)
    }
    // (the page measures itself; what lies over it, a new chat and the field for a task, did not know that a phone is narrow)
    .environment(\.isNarrow, room == .compact).coordinateSpace(.named(Desk.space)).moves(.easeOut(duration: 0.12), desk.seek == nil)
    .onChange(of: phase, initial: true) { desk.isSeen = phase != .background }
    .moves(.easeOut(duration: 0.16), desk.opener == nil)
    .background(T.page.ignoresSafeArea())
    .sheet(isPresented: Bindable(desk).showsSettings) { SettingsView(desk: desk) }
    .onAppear { Self.shown = desk; Boot.shared.ownChat = { Self.shown?.shows($0) }; Boot.shared.ownWork = { Self.shown?.isSending == true }; Boot.shared.ownStep = { [desk] n, v in if n == "settings" { desk.showsSettings = true; return true }; if n == "thumb" { ThumbSpots.show(v); return true }; return await desk.step(n, v) } }
  }
}

/// what stands over the page at the right
private struct Bar: View {
  let desk: Desk
  @Environment(\.isSlim) private var slim
  @Environment(\.horizontalSizeClass) private var size
  var body: some View {
    HStack(spacing: 4) {
      if Boot.shared.isDemo, !Boot.shared.isStage { DemoMark() }
      Spacer(minLength: 0)
      if desk.pinsAside, !desk.pins.isEmpty { PinSwitch(desk: desk) }
      Button { desk.showsSettings = true } label: { Image(systemName: "gearshape").font(.system(size: 17, weight: .medium)).foregroundStyle(T.text2).touchable() }.buttonStyle(.plain).mark(.settings).accessibilityLabel(L("ตั้งค่า", "Settings"))
    }.padding(.leading, slim ? 16 : 18).padding(.trailing, slim ? 8 : 18).frame(height: size == .compact ? 40 : 52)
  }
}

/// the server cannot be reached: the page shows what it told last, and this says so
private struct Line: View {
  let t: LineTrouble
  var body: some View {
    HStack(spacing: 12) {
      Image(systemName: t.symbol).font(.system(size: 15, weight: .medium)).foregroundStyle(T.needsText)
      Txt(t.words, .body, T.text).fixedSize(horizontal: false, vertical: true)
      Spacer(minLength: 8)
      Button(t.button, action: t.run).buttonStyle(Pill(height: 36))
    }.padding(.horizontal, 16).padding(.vertical, 10).background(T.card, in: .rect(cornerRadius: 14, style: .continuous)).frame(maxWidth: 780).padding(.horizontal, 24).padding(.bottom, 14)
  }
}

extension ConnectStyle {
  @MainActor static var purrclaws: ConnectStyle {
    ConnectStyle(name: "purrclaws", about: L("คุยกับแมวของคุณ บน thClaws และ omp", "Chat with your cats, on thClaws and omp"), tint: T.accent, ground: T.page, card: T.card, text: T.text, second: T.text2) {
      AppMark().fill(T.accent).frame(width: 88, height: 84)
    }
  }
}
