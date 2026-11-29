// Draws notvscode's placeholder icon (plan 7E Task 6): a 1024x1024 rounded square in Dark
// Modern's `editor.background` (#1F1F1F, corner radius 224) with "nv" in its `focusBorder`
// (#0078D4), bold system monospaced. Not VS Code's artwork.
//
//     swift scripts/gen-icon.swift assets/icon/notvscode-1024.png
//
// The PNG is committed, so builds never need Swift.
import AppKit
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

guard CommandLine.arguments.count == 2 else {
    FileHandle.standardError.write("usage: gen-icon.swift OUT.png\n".data(using: .utf8)!)
    exit(2)
}
let out = URL(fileURLWithPath: CommandLine.arguments[1])
let size = 1024
let space = CGColorSpace(name: CGColorSpace.sRGB)!
guard
    let ctx = CGContext(
        data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
        space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
else {
    FileHandle.standardError.write("cannot create the bitmap\n".data(using: .utf8)!)
    exit(1)
}

func rgb(_ hex: UInt32) -> CGColor {
    CGColor(
        srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
        blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
}

let rect = CGRect(x: 0, y: 0, width: size, height: size)
ctx.addPath(CGPath(roundedRect: rect, cornerWidth: 224, cornerHeight: 224, transform: nil))
ctx.setFillColor(rgb(0x1F1F1F))
ctx.fillPath()

let font = NSFont.monospacedSystemFont(ofSize: 520, weight: .bold)
let text = NSAttributedString(
    string: "nv",
    attributes: [
        .font: font,
        .foregroundColor: NSColor(cgColor: rgb(0x0078D4))!,
    ])
let line = CTLineCreateWithAttributedString(text)
let bounds = CTLineGetImageBounds(line, ctx)
ctx.textPosition = CGPoint(
    x: (CGFloat(size) - bounds.width) / 2 - bounds.minX,
    y: (CGFloat(size) - bounds.height) / 2 - bounds.minY)
CTLineDraw(line, ctx)

guard let image = ctx.makeImage(),
    let dest = CGImageDestinationCreateWithURL(out as CFURL, UTType.png.identifier as CFString, 1, nil)
else {
    FileHandle.standardError.write("cannot write \(out.path)\n".data(using: .utf8)!)
    exit(1)
}
CGImageDestinationAddImage(dest, image, nil)
if !CGImageDestinationFinalize(dest) {
    FileHandle.standardError.write("cannot write \(out.path)\n".data(using: .utf8)!)
    exit(1)
}
