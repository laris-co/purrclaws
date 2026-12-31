import SwiftUI
import UIKit
public typealias PlatformImage = UIImage
typealias PlatformColor = UIColor

extension Image {
  public init(platform i: PlatformImage) {
    self.init(uiImage: i)
  }
}

@MainActor public enum Clip {
  public static func copy(_ s: String) {
    UIPasteboard.general.string = s
  }
}

@MainActor public enum Motion {
  /// the person asked for less motion
  public static var isLess: Bool {
    UIAccessibility.isReduceMotionEnabled
  }
}
