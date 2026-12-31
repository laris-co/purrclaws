import Foundation

/// a cat, or a folder on the server, that a chat can be begun with
public struct Folder: Codable, Identifiable, Equatable, Sendable {
  public var path: String
  /// when somebody talked there last, ms since epoch; 0: never
  public var used: Double
  /// what the cat is called, else what its folder is called
  public var name = ""
  public var id: String { path }
  public var soul: String { Soul.key(path) }
  public init(path: String, used: Double, name: String = "") { (self.path, self.used, self.name) = (path, used, name) }
}
