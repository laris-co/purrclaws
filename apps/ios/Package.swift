// swift-tools-version: 6.2
import PackageDescription

// From OC Next (MIT, see README.md): OracleCore talks to the server and keeps the state, OracleKit holds the parts that have behaviour but
// no look. The app itself is in App/.
let settings: [SwiftSetting] = [.swiftLanguageMode(.v5), .enableUpcomingFeature("BareSlashRegexLiterals")]
let package = Package(
  name: "OracleParts", defaultLocalization: "th", platforms: [.macOS(.v26), .iOS(.v26)],
  products: [.library(name: "OracleCore", targets: ["OracleCore"]), .library(name: "OracleKit", targets: ["OracleKit"])],
  targets: [.target(name: "OracleCore", swiftSettings: settings), .target(name: "OracleKit", dependencies: ["OracleCore"], swiftSettings: settings)]
)
