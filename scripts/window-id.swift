// Prints the CGWindowID of the first on-screen window owned by a process named
// CommandLine.arguments[1] (for `screencapture -l <id>`). Exits 1 when there is none.
import CoreGraphics
import Foundation

let owner = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "notvscode"
let options: CGWindowListOption = [.optionAll]
let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] ?? []
for w in windows {
    if (w[kCGWindowOwnerName as String] as? String) == owner,
        (w[kCGWindowLayer as String] as? Int) == 0,
        let id = w[kCGWindowNumber as String] as? Int
    {
        print(id)
        exit(0)
    }
}
exit(1)
