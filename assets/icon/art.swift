// The app icon's flat art, for `icon.py`: art OUT.png
// Dark grey left of the seam, white right of it, the words in the other colour on each side.
import AppKit

let side = 1024
let c = CGContext(
  data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
  space: CGColorSpace(name: CGColorSpace.sRGB)!,
  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
c.translateBy(x: 512, y: 512)
let canvas = CGRect(x: -512, y: -512, width: 1024, height: 1024)
let dark = CGColor(srgbRed: 0.17, green: 0.17, blue: 0.1734, alpha: 1)
let light = CGColor(srgbRed: 0.985, green: 0.985, blue: 1, alpha: 1)

// The seam runs down through the V's point and on between "Co" and "de".
let white = CGMutablePath()
white.move(to: CGPoint(x: 130, y: 600))
white.addCurve(
  to: CGPoint(x: 0, y: 118), control1: CGPoint(x: 150, y: 400), control2: CGPoint(x: 0, y: 330))
white.addCurve(
  to: CGPoint(x: 0, y: -122), control1: CGPoint(x: 0, y: 30), control2: CGPoint(x: 0, y: -40))
white.addCurve(
  to: CGPoint(x: -130, y: -600), control1: CGPoint(x: 0, y: -330),
  control2: CGPoint(x: -150, y: -400))
white.addLine(to: CGPoint(x: 700, y: -600))
white.addLine(to: CGPoint(x: 700, y: 600))
white.closeSubpath()

/// `s` in the system's heaviest weight, `width` wide, centred on (0, `y`).
func word(_ s: String, width: CGFloat, y: CGFloat) -> CGPath {
  let line = CTLineCreateWithAttributedString(
    NSAttributedString(
      string: s, attributes: [.font: NSFont.systemFont(ofSize: 200, weight: .black), .kern: -2]))
  let path = CGMutablePath()
  for run in CTLineGetGlyphRuns(line) as! [CTRun] {
    let n = CTRunGetGlyphCount(run)
    var glyphs = [CGGlyph](repeating: 0, count: n)
    var at = [CGPoint](repeating: .zero, count: n)
    CTRunGetGlyphs(run, CFRange(), &glyphs)
    CTRunGetPositions(run, CFRange(), &at)
    let font = (CTRunGetAttributes(run) as NSDictionary)[kCTFontAttributeName] as! CTFont
    for i in 0..<n {
      if let glyph = CTFontCreatePathForGlyph(font, glyphs[i], nil) {
        path.addPath(glyph, transform: CGAffineTransform(translationX: at[i].x, y: at[i].y))
      }
    }
  }
  let box = path.boundingBoxOfPath
  let k = width / box.width
  var t = CGAffineTransform(translationX: 0, y: y).scaledBy(x: k, y: k)
    .translatedBy(x: -box.midX, y: -box.midY)
  return path.copy(using: &t)!
}
let words = CGMutablePath()
words.addPath(word("NVS", width: 600, y: 122))
words.addPath(word("Code", width: 600, y: -126))

func paint(_ ground: CGColor, _ ink: CGColor) {
  c.setFillColor(ground)
  c.fill(canvas)
  c.setFillColor(ink)
  c.addPath(words)
  c.fillPath()
}
paint(dark, light)
c.addPath(white)
c.clip()
paint(light, dark)
try! NSBitmapImageRep(cgImage: c.makeImage()!).representation(using: .png, properties: [:])!
  .write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
