import Foundation

/// what a listener has to hear when `old` became this
struct Herd: Sendable {
  var all: [String: Body] = [:]
  /// what the cats are called, by the id of their soul
  var names: [String: String] = [:]
  var souls: [Soul] { Soul.all(Array(all.values), names: names) }
}
