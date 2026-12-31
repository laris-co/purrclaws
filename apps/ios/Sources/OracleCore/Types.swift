import Foundation

// The shapes every app draws. No JSON here: Wire.swift holds what purrbot sends, Transcript.swift turns it into these.

/// "solis" an oracle · "solis~k3x9" a topic with it · "b:<team>/<bot>" a team's bot · "g:<room>" a group ·
/// "s:<session>" any agent session that runs on this Mac
public typealias ChatID = String

/// how someone looks: a picture when there is one, else the emoji on the colour
public struct Face: Hashable, Codable, Sendable {
  public var emoji: String
  /// "#C9A227"
  public var color: String
  public var image: URL?
  public init(emoji: String, color: String, image: URL? = nil) { self.emoji = emoji; self.color = color; self.image = image }
}

/// what a running turn does at this moment
public struct Doing: Codable, Equatable, Sendable {
  public enum Kind: String, Codable, Sendable { case think, write, tool }
  public var kind: Kind
  /// the tool's name (Bash, Read, Edit, mcp__x__y)
  public var tool: String?
  /// one short line: the command, the file, the search words
  public var detail: String?
  public init(_ kind: Kind, tool: String? = nil, detail: String? = nil) { self.kind = kind; self.tool = tool; self.detail = detail }
}

public enum Author: String, Codable, Sendable {
  /// the person
  case me
  case oracle
  /// a line of the system: a summary of the older part, "you stopped this"
  case note
}

