import OracleCore
import SwiftUI

/// Drives the app from the command line, so that its picture can be taken and what it does be checked:
///   --server https://… --look dark --lang en --do "settled;watch=Siam;reply=hello;still;tell;shot=/tmp/a.png"
/// The steps are the pages' own (Desk/Steps.swift), and `wait=SECONDS`, `shot=FILE` (it says so and waits until somebody outside has made the file: an app cannot take a picture of the
/// whole screen), `settings`. At the end it says "STAGE done" and stays open
@MainActor enum Stage {
  static func run(_ boot: Boot, _ script: String) async {
    setvbuf(stdout, nil, _IOLBF, 0)
    print("STAGE begins")
    try? await Task.sleep(for: .seconds(0.3))
    for part in script.split(separator: ";", omittingEmptySubsequences: true) {
      let p = part.split(separator: "=", maxSplits: 1).map(String.init), name = p[0].trimmingCharacters(in: .whitespaces), v = p.count > 1 ? p[1] : ""
      switch name {
      case "wait": try? await Task.sleep(for: .seconds(Double(v) ?? 1))
      case "url": if let u = URL(string: v) { boot.open(u) }
      case "shot":
        try? await Task.sleep(for: .seconds(0.6))
        try? FileManager.default.removeItem(atPath: v)
        print("SHOT \(v)")
        for _ in 0..<900 where !FileManager.default.fileExists(atPath: v) { try? await Task.sleep(for: .seconds(0.1)) }
      default: if await boot.ownStep?(name, v) != true { print("STAGE unknown step \(name)") }
      }
    }
    print("STAGE done")
  }
}
