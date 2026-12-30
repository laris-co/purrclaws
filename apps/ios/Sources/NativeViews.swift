import SwiftUI

let ginger = Color(red: 0.91, green: 0.54, blue: 0.17)
let ink = Color(red: 0.086, green: 0.075, blue: 0.059)

// purrclaws, native: Bots -> sessions -> chat (streaming, approval cards), Chats, the 3D Office, Machines, and the full web
// app as the first tab.
struct MainTabs: View {
    let server: Server; let client: PurrClient
    @Binding var showAdd: Bool
    @StateObject private var model = PurrModel()
    @Environment(\.horizontalSizeClass) var hsc
    // the tab to open on: home, bots, chats, office or machines. A launch argument picks it for tests and screenshots
    // (`xcrun simctl launch <device> co.laris.purrclaws -PurrclawsTab office`).
    @State private var tab = UserDefaults.standard.string(forKey: "PurrclawsTab") ?? "home"
    var body: some View {
        // Nat 2026-11-29: "the web is best ... we should back to the web". The web app is the first tab and the
        // home; the native tabs are what the web cannot do on a tablet (Ghostty terminal, other machines).
        // Tab names follow the web's menu (web/src/nav.ts, 2026-12-07): Bots, Chats, Office, as the sidebar and the
        // phone tab bar call them.
        TabView(selection: $tab) {
            WebScreen(server: server, showAdd: $showAdd)
                .tabItem { Label("purrclaws", systemImage: "cat.fill") }.tag("home")
            Group {
                if hsc == .regular { SplitBots(model: model, client: client, showAdd: $showAdd) }
                else { NavigationStack { BotsView(model: model, client: client, showAdd: $showAdd) } }
            }
            .tabItem { Label("Bots", systemImage: "cat") }.tag("bots")
            NavigationStack { RecentView(model: model, client: client) }
                .tabItem { Label("Chats", systemImage: "bubble.left.and.text.bubble.right") }.tag("chats")
            // the 3D office, full screen: every bot at its desk, live. inapp=1: no web tab bar over the app's own
            WebScreen(server: server, showAdd: $showAdd, route: "/office?inapp=1", menu: false)
                .tabItem { Label("Office", systemImage: "building.2") }.tag("office")
            NavigationStack { MachinesView(client: client) }
                .tabItem { Label("Machines", systemImage: "server.rack") }.tag("machines")
        }
        .tint(ginger)
        .task { await model.load(client); await model.poll(client) }
    }
}

// iPad: bots | sessions | chat side by side in landscape. Portrait has no room for three columns: iPadOS folds the
// bot list away there, also with .balanced (checked 2026-12-07 on iPad mini and iPad Pro 13). So portrait gets two
// columns, the bot list beside that bot's sessions, and a session opens its chat in place (the iPhone's SessionsView).
struct SplitBots: View {
    @ObservedObject var model: PurrModel; let client: PurrClient
    @Binding var showAdd: Bool
    // the bot to open on, like PurrclawsTab: a launch argument for tests and screenshots (-PurrclawsBot neo-oracle)
    @State private var bot: String? = UserDefaults.standard.string(forKey: "PurrclawsBot")
    @State private var pick: String?     // a session id, or "new" for a new session in this bot's folder
    @State private var columns: NavigationSplitViewVisibility = .all
    var group: BotGroup? { model.bots.first { $0.id == bot } }
    var body: some View {
        GeometryReader { geo in
            if geo.size.width > geo.size.height { threeColumns } else { twoColumns }
        }
        .onChange(of: bot) { pick = nil }
    }
    var botList: some View {
        List(model.bots, selection: $bot) { b in
            BotRow(model: model, client: client, bot: b).tag(b.id)
                .listRowBackground(RoundedRectangle(cornerRadius: 18).fill(b.id == bot ? ginger.opacity(0.26) : .clear))   // the solid tint hides the grey lines
        }
        .navigationTitle("Bots").refreshable { await model.load(client) }
        .toolbar { ToolbarItem(placement: .topBarTrailing) { Button { showAdd = true } label: { Image(systemName: "qrcode.viewfinder") } } }
    }
    // portrait: the bot list stays beside the sessions (.balanced shares the width instead of laying the list over them)
    var twoColumns: some View {
        NavigationSplitView(columnVisibility: $columns) {
            botList
        } detail: {
            if let b = bot {
                NavigationStack { SessionsView(model: model, client: client, bot: b) }.id(b)
            } else {
                ContentUnavailableView("Pick a bot", systemImage: "cat", description: Text("Its sessions open here."))
            }
        }
        .navigationSplitViewStyle(.balanced)
    }
    var threeColumns: some View {
        NavigationSplitView(columnVisibility: $columns) {
            botList
        } content: {
            if let g = group {
                List(selection: $pick) {
                    Label("New chat", systemImage: "square.and.pencil").foregroundStyle(ginger).font(.headline).tag("new")
                    ForEach(g.sessions) { s in
                        SessionRow(s: s, working: model.working.contains(s.sessionId), waiting: model.waiting.contains(s.sessionId)).tag(s.sessionId)
                    }
                }
                .navigationTitle(g.title).refreshable { await model.load(client) }
            } else {
                ContentUnavailableView("Pick a bot", systemImage: "cat")
            }
        } detail: {
            detail
        }
    }
    @ViewBuilder var detail: some View {
        if let g = group, let p = pick {
            if p == "new" {
                ChatView(client: client, title: "New chat", sessionId: nil, cwd: g.cwd).id("new-" + g.id)
            } else if let s = g.sessions.first(where: { $0.sessionId == p }) {
                ChatView(client: client, title: s.title, sessionId: s.sessionId, cwd: s.cwd ?? "").id(s.sessionId)
            }
        } else {
            ContentUnavailableView("Pick a session", systemImage: "bubble.left.and.bubble.right")
        }
    }
}

struct BotRow: View {
    @ObservedObject var model: PurrModel; let client: PurrClient
    let bot: BotGroup
    var body: some View {
        HStack(spacing: 14) {
            BotAvatar(name: bot.title, cwd: bot.cwd, client: client)
            VStack(alignment: .leading, spacing: 2) {
                Text(bot.title).font(.headline)
                if !bot.say.isEmpty { Text(bot.say).font(.caption).foregroundStyle(.secondary).lineLimit(2) }
                Text(bot.sessions.first.map { "\(bot.sessions.count) \(bot.sessions.count == 1 ? "session" : "sessions") · \($0.date.formatted(.relative(presentation: .named)))" } ?? "no chat yet")
                    .font(.caption).foregroundStyle(.secondary)
            }
            Spacer()
            if bot.sessions.contains(where: { model.waiting.contains($0.sessionId) }) {
                Image(systemName: "exclamationmark.circle.fill").foregroundStyle(ginger)
            } else if bot.sessions.contains(where: { model.working.contains($0.sessionId) }) {
                Circle().fill(.green).frame(width: 9, height: 9)
            }
        }.padding(.vertical, 4)
    }
}

/// a bot: a member of a team, or a folder that has chats
struct BotGroup: Identifiable, Hashable {
    let id: String; let title: String; let cwd: String; let say: String; let sessions: [SessionInfo]
}

@MainActor final class PurrModel: ObservableObject {
    @Published var sessions: [SessionInfo] = []
    @Published var members: [PurrClient.Member] = []
    @Published var working: Set<String> = []
    @Published var waiting: Set<String> = []
    @Published var error: String?
    func load(_ c: PurrClient) async {
        members = await c.members()
        do { sessions = try await c.sessions(); working = Set((try? await c.working()) ?? []); waiting = Set((try? await c.waiting()) ?? []); error = nil }
        catch { self.error = error.localizedDescription }
    }
    /// working / waiting every 10 s while the app is open (the list itself on pull-to-refresh)
    func poll(_ c: PurrClient) async {
        while !Task.isCancelled {
            try? await Task.sleep(for: .seconds(10))
            if let w = try? await c.working() { working = Set(w) }
            if let w = try? await c.waiting() { waiting = Set(w) }
        }
    }
    var bots: [BotGroup] {
        // a chat in a member's home is that member's; every other one belongs to its folder
        func member(_ s: SessionInfo) -> PurrClient.Member? {
            members.first { m in m.cwd.map { s.cwd == $0 || s.cwd?.hasPrefix($0 + "/") == true } ?? false }
        }
        let newest = { (l: [SessionInfo]) in l.sorted { $0.lastModified > $1.lastModified } }
        let theirs = Dictionary(grouping: sessions, by: { member($0)?.id })
        let team = members.map { BotGroup(id: $0.id, title: $0.name, cwd: $0.cwd ?? "", say: $0.title ?? "", sessions: newest(theirs[$0.id] ?? [])) }
        let folders = Dictionary(grouping: theirs[nil] ?? [], by: \.bot).map { name, l in
            let l = newest(l)
            return BotGroup(id: name, title: prettyBot(name), cwd: l.first?.cwd ?? "", say: "", sessions: l)
        }
        return team + folders.sorted { ($0.sessions.first?.lastModified ?? 0) > ($1.sessions.first?.lastModified ?? 0) }
    }
}

func botColor(_ name: String) -> Color {
    let palette: [Color] = [.orange, .teal, .pink, .purple, .indigo, .mint, .red, .cyan, .yellow, .green]
    // a stable hash (Swift's hashValue changes every launch, so colours would shuffle)
    let h = name.unicodeScalars.reduce(UInt32(5381)) { ($0 << 5) &+ $0 &+ $1.value }
    return palette[Int(h % UInt32(palette.count))]
}
func prettyBot(_ name: String) -> String {
    name.replacingOccurrences(of: "-oracle", with: "").split(separator: "-").map { $0.capitalized }.joined(separator: " ")
}

struct BotAvatar: View {
    let name: String; var cwd: String = ""; var client: PurrClient? = nil; var size: CGFloat = 40
    @State private var img: UIImage?
    var body: some View {
        ZStack {
            if let img { Image(uiImage: img).resizable().scaledToFill() }
            else {
                RoundedRectangle(cornerRadius: size * 0.28).fill(botColor(name).gradient)
                Image(systemName: "cat.fill").font(.system(size: size * 0.5)).foregroundStyle(.white)
            }
        }
        .frame(width: size, height: size).clipShape(RoundedRectangle(cornerRadius: size * 0.28))
        .task(id: name) {
            guard let client, !cwd.isEmpty else { return }
            let key = name.hasSuffix("-oracle") ? "oracle:\(name)" : cwd
            if let d = await client.icon(key: key, folder: cwd) { img = UIImage(data: d) }
        }
    }
}

struct BotsView: View {
    @ObservedObject var model: PurrModel; let client: PurrClient
    @Binding var showAdd: Bool
    var body: some View {
        List {
            if let e = model.error { Text(e).foregroundStyle(.red).font(.footnote) }
            ForEach(model.bots) { bot in
                NavigationLink(value: bot.id) { BotRow(model: model, client: client, bot: bot) }
            }
        }
        .navigationTitle("Bots")
        .navigationDestination(for: String.self) { id in
            SessionsView(model: model, client: client, bot: id)
        }
        .refreshable { await model.load(client) }
        .toolbar { ToolbarItem(placement: .topBarTrailing) { Button { showAdd = true } label: { Image(systemName: "qrcode.viewfinder") } } }
    }
}

struct SessionRow: View {
    let s: SessionInfo; let working: Bool; var waiting: Bool = false
    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack {
                Text(s.title).font(.body.weight(.medium)).lineLimit(2)
                Spacer()
                if waiting { Image(systemName: "exclamationmark.circle.fill").foregroundStyle(ginger) }
                else if working { ProgressView().controlSize(.mini) }
            }
            Text(s.date.formatted(.relative(presentation: .named))).font(.caption).foregroundStyle(.secondary)
        }.padding(.vertical, 2)
    }
}

struct SessionsView: View {
    @ObservedObject var model: PurrModel; let client: PurrClient; let bot: String
    var group: BotGroup? { model.bots.first { $0.id == bot } }
    var list: [SessionInfo] { group?.sessions ?? [] }
    var body: some View {
        List {
            if let cwd = group?.cwd, !cwd.isEmpty {
                NavigationLink { ChatView(client: client, title: "New chat", sessionId: nil, cwd: cwd) } label: {
                    Label("New chat", systemImage: "square.and.pencil").foregroundStyle(ginger).font(.headline)
                }
            }
            ForEach(list) { s in
                NavigationLink { ChatView(client: client, title: s.title, sessionId: s.sessionId, cwd: s.cwd ?? "") } label: {
                    SessionRow(s: s, working: model.working.contains(s.sessionId), waiting: model.waiting.contains(s.sessionId))
                }
            }
        }
        .navigationTitle(group?.title ?? prettyBot(bot))
        .refreshable { await model.load(client) }
    }
}

struct RecentView: View {
    @ObservedObject var model: PurrModel; let client: PurrClient
    var body: some View {
        List(model.sessions.prefix(60)) { s in
            NavigationLink { ChatView(client: client, title: s.title, sessionId: s.sessionId, cwd: s.cwd ?? "") } label: {
                HStack(spacing: 12) { BotAvatar(name: s.bot, cwd: s.cwd ?? "", client: client, size: 30); SessionRow(s: s, working: model.working.contains(s.sessionId), waiting: model.waiting.contains(s.sessionId)) }
            }
        }
        .navigationTitle("Chats")
        .refreshable { await model.load(client) }
    }
}
