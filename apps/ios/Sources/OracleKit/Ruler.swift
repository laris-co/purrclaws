import SwiftUI

/// How wide words are in a system font, without laying them out: for what has to know before it is drawn how much of it has room. Each is measured once
@MainActor public enum Ruler {
  private static var known: [String: CGFloat] = [:]
  public static func width(_ words: String, _ size: CGFloat, _ weight: Font.Weight = .regular) -> CGFloat {
    let heavy = [Font.Weight.regular, .medium, .semibold, .bold].firstIndex(of: weight) ?? 0, key = "\(size) \(heavy) \(words)"
    if let w = known[key] { return w }
    let font = UIFont.systemFont(ofSize: size, weight: [.regular, .medium, .semibold, .bold][heavy])
    if known.count > 4000 { known = [:] }
    let wide = (words as NSString).size(withAttributes: [.font: font]).width.rounded(.up)
    known[key] = wide
    return wide
  }
  public static func width(_ words: String, _ r: Role) -> CGFloat { width(words, r.size, r.weight) }
}
