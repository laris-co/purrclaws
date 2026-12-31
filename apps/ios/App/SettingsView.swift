import OracleCore
import OracleKit
import SwiftUI

/// which server this device talks to and who is there, then language and appearance
struct SettingsView: View {
  let desk: Desk
  @Bindable private var p = Prefs.shared
  @Environment(\.dismiss) private var dismiss
  @State private var leaves = false
  private var boot: Boot { .shared }
  var body: some View {
    NavigationStack {
      Form {
        Section {
          LabeledContent(boot.server?.name ?? "purrclaws") { Text(state) }
          if let u = boot.server?.address { LabeledContent(L("ที่อยู่", "Address")) { Text(u.host() ?? "").lineLimit(1).truncationMode(.middle).textSelection(.enabled) } }
          if case .offline = boot.link.connection { Button(L("ลองต่อตอนนี้", "Try now")) { boot.link.reconnect() } }
          Button(L("ใช้เซิร์ฟเวอร์อื่น", "Use another server")) { leaves = true }
            .confirmationDialog(L("ออกจาก \(boot.server?.name ?? "purrclaws")?", "Leave \(boot.server?.name ?? "purrclaws")?"), isPresented: $leaves, titleVisibility: .visible) { Button(L("ใช้เซิร์ฟเวอร์อื่น", "Use another server")) { boot.leave() } } message: { Text(L("จะกลับมาต้องใส่ที่อยู่อีกครั้ง", "To come back, type its address once more.")) }
        } header: { Text(L("เซิร์ฟเวอร์", "Server")) }
        Section {
          ForEach(desk.workspaces) { m in
            LabeledContent { Text(m.isLoose ? L("\(m.sessions.count) แชต", "\(m.sessions.count) chats") : L("แหมว \(m.sessions.count) ตัว", "\(m.sessions.count) cats")) } label: { Label(m.name, systemImage: m.symbol) }
          }
        } header: { Text(L("ใครอยู่ที่นั่น", "Who is there")) } footer: { Text(L("ทีมมาจากไฟล์ charter บนเซิร์ฟเวอร์", "The teams come from the charter on the server")) }
        Section {
          Picker(L("ภาษา", "Language"), selection: $p.lang) { Text("ไทย").tag(Lang.th); Text("English").tag(Lang.en) }
          Picker(L("หน้าจอ", "Appearance"), selection: $p.look) { Text(L("ตามเครื่อง", "Automatic")).tag(Look.auto); Text(L("สว่าง", "Light")).tag(Look.light); Text(L("มืด", "Dark")).tag(Look.dark) }
        } footer: { Text(L("purrclaws \(Self.version) · หน้าตามาจาก Oracle Desk ของ OC Next", "purrclaws \(Self.version) · its look is Oracle Desk, from OC Next")) }
      }
      .navigationTitle(L("ตั้งค่า", "Settings")).navigationBarTitleDisplayMode(.inline)
      .toolbar { ToolbarItem(placement: .confirmationAction) { Button(L("เสร็จ", "Done")) { dismiss() }.mark(.close) } }
    }
  }
  private static var version: String { Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "" }
  private var state: String { switch boot.link.connection { case .online: L("ต่ออยู่", "connected"); case .connecting: L("กำลังต่อ", "connecting"); case .offline: L("ต่อไม่ติด กำลังลองใหม่", "not connected, trying again") } }
}
