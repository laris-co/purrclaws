import Foundation

// Who there is, as the pages see it. A SOUL is a cat, by its folder. A BODY is one chat with it: a cat has as many as somebody began.

/// one chat with a cat, or with a folder that belongs to nobody; or a group
public struct Body: Identifiable, Equatable, Sendable {
  /// the chat's id on the server; "new-…" as long as nobody has said anything in it, "g:…" for a group
  public var id: String
  /// the workspace it is in: its id, and what it is called
  public var space: String, spaceName: String
  public var team: String
  /// Where it stands for whoever looks at it. A chat that was begun here keeps that of its empty beginning, whatever id the server gives it
  public var seat: String
  /// what the cat is called
  public var name: String
  /// what the chat is about; "": nobody has said anything yet
  public var title: String
  /// working, idle, done (and not read yet), blocked (it waits for the person)
  public var status: String
  /// the cat's folder
  public var cwd: String
  /// when something was said last, ms; 0: never
  public var changed: Double = 0
  /// it leads its team
  public var isLead = false
  /// what the cat is there for, as its team wrote it
  public var role = ""
  public var chat: ChatID { "s:" + id }
  /// "Clowder/Clowder": the same for everybody in a team
  public var place: String { spaceName + "/" + team }
  public var soul: String { Soul.key(cwd) }
  /// a cat in its team, whichever chat it is: a pin is of the cat
  public var spot: String { "\(soul)@\(place)" }
  /// the same but for the time: that alone draws nothing anew
  var seen: Body { var b = self; b.changed = 0; return b }
}

public struct Soul: Identifiable, Equatable, Sendable {
  /// its folder's name, or "owner/repository" where it is one of those
  public var id: String
  public var name: String
  public var bodies: [Body]

  public static func key(_ cwd: String) -> String {
    let parts = cwd.split(separator: "/").map(String.init)
    if let i = parts.lastIndex(of: "github.com"), parts.count > i + 2 { return parts[i + 1] + "/" + parts[i + 2] }
    return parts.last ?? "/"
  }
  /// everybody once, by name
  static func all(_ bodies: [Body]) -> [Soul] {
    Dictionary(grouping: bodies, by: \.soul).map { Soul(id: $0, name: $1[0].name, bodies: $1.sorted { ($0.place, $0.id) < ($1.place, $1.id) }) }.sorted { ($0.name.lowercased(), $0.id) < ($1.name.lowercased(), $1.id) }
  }
  var seen: Soul { var s = self; s.bodies = s.bodies.map(\.seen); return s }
}

/// a workspace with its teams; or one of the two places that are none (CatHouse.others, .rooms)
public struct Space: Identifiable, Equatable, Sendable {
  public var id: String, name: String, teams: [String]
}
