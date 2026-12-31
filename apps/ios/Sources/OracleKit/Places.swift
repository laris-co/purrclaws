import OracleCore
import SwiftUI

/// what a chat does, in plain words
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

extension ReachBoard {
  /// how a cat looks: its picture, else two letters of its name on a colour. "Homekeeper" is Ho, "Night Watch" NW
  public func face(_ soul: String, called name: String) -> Face {
    let f = faces[soul], w = name.split(separator: " ")
    let letters = w.count > 1 ? w.prefix(2).map { $0.prefix(1).uppercased() }.joined() : name.prefix(1).uppercased() + name.dropFirst().prefix(1).lowercased()
    return Face(emoji: f?.image == nil ? letters : "", color: f?.color ?? Called.colour(name), image: f?.image)
  }
}
