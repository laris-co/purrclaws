import OracleCore
import OracleKit
import SwiftUI

@main struct PurrclawsApp: App {
  @UIApplicationDelegateAdaptor(KitDelegate.self) private var delegate
  init() { Boot.begin("maus").ownStep = { name, _ in if name == "talk", let n = Boot.shared?.nav, let c = n.chat { VoiceDoor.shared.open(n, c); return true }; return false } }
  var body: some Scene {
    WindowGroup {
      Doorway(.maus) { Root(nav: $0) }
    }
    .commands { KitCommands(nav: Boot.shared.nav) { ListModel.ids($0) } }
    // a chat in a window of its own (iPad)
    WindowGroup(id: "chat", for: ChatID.self) { $id in OwnWindow($id) { Root(nav: $0) } }
  }
}

extension ConnectStyle {
  @MainActor static var maus: ConnectStyle { ConnectStyle(name: "purrclaws", about: L("คุยกับแมวของคุณ บน thClaws และ omp", "Chat with your cats, on thClaws and omp"), tint: T.accent, ground: T.side, card: T.sheet, text: T.text, second: T.text2) {
    AppMark().fill(T.accent).frame(width: 88, height: 84)
  } }
}
