import OracleCore
import SwiftUI

// Words for what runs in a pane somewhere, the same in every app that shows places.

/// herdr's words for a pane, in plain ones
@MainActor public enum BodyState {
  public static func words(_ status: String) -> String {
    switch status {
    case "blocked": L("รอคุณตอบ", "waiting for you")
    case "working": L("กำลังทำ", "working")
    case "done": L("เสร็จแล้ว", "finished")
    default: L("ว่าง", "free")
    }
  }
}

extension Soul {
  /// the look the person gave it, else its letters on a colour: the same in every place
  @MainActor public func face(_ board: ReachBoard) -> Face {
    let f = board.faces[id]
    return Face(emoji: f?.image == nil ? letters : "", color: f?.color ?? Called.colour(name), image: f?.image)
  }
  /// two letters tell more than one: "Homekeeper" Ho, "Night Watch" NW
  private var letters: String {
    let w = name.split(separator: " ")
    return w.count > 1 ? w.prefix(2).map { $0.prefix(1).uppercased() }.joined() : name.prefix(1).uppercased() + name.dropFirst().prefix(1).lowercased()
  }
}
