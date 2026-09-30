// Prints "<CGWindowID> <width> <height>" (points) of the first on-screen, non-empty, layer-0
// window owned by a process named CommandLine.arguments[1], for `screencapture -l <id>`.
// Exits 1 when there is none, and 2 when that process is the frontmost app (a capture must
// show the window inactive, like the reference, without anything being activated).
import AppKit
import CoreGraphics
import Foundation

let owner = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "notvscode"
if NSWorkspace.shared.frontmostApplication?.localizedName == owner {
    FileHandle.standardError.write("\(owner) is the frontmost app\n".data(using: .utf8)!)
    exit(2)
}
let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] ?? []
for w in windows {
    guard (w[kCGWindowOwnerName as String] as? String) == owner,
        (w[kCGWindowLayer as String] as? Int) == 0,
        let id = w[kCGWindowNumber as String] as? Int,
        let b = w[kCGWindowBounds as String] as? [String: Any],
        let width = b["Width"] as? Double, let height = b["Height"] as? Double,
        width > 0, height > 0
    else { continue }
    print(id, Int(width), Int(height))
    exit(0)
}
exit(1)
