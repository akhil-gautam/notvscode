// Draws the app icon: swift assets/icon/icon.swift [OUT_DIR]
//
// An N of parallel lines folded over and under, white on black, its two open ends running out
// of focus. `notvscode-1024.png` is the icon; at 32 and 16 px its four lines would run
// together, so `notvscode-32.png` has two and `notvscode-16.png` one, and both stay sharp.
import AppKit
import CoreImage.CIFilterBuiltins

let space = CGColorSpace(name: CGColorSpace.sRGB)!
let canvas = CGRect(x: 0, y: 0, width: 1024, height: 1024)
let black = CGColor(srgbRed: 0.055, green: 0.055, blue: 0.063, alpha: 1)
let white = CGColor(srgbRed: 0.97, green: 0.97, blue: 0.96, alpha: 1)

func bitmap(_ side: Int = 1024, _ draw: (CGContext) -> Void) -> CGImage {
  let c = CGContext(
    data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0, space: space,
    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
  c.interpolationQuality = .high
  c.scaleBy(x: CGFloat(side) / 1024, y: CGFloat(side) / 1024)
  draw(c)
  return c.makeImage()!
}

/// Apple's icon grid: an 824 px tile with continuous corners.
let tile = CGMutablePath()
for i in 0..<720 {
  let t = CGFloat(i) / 720 * 2 * .pi
  func at(_ v: CGFloat) -> CGFloat { 512 + 412 * copysign(pow(abs(v), 2 / 5), v) }
  let p = CGPoint(x: at(cos(t)), y: at(sin(t)))
  i == 0 ? tile.move(to: p) : tile.addLine(to: p)
}
tile.closeSubpath()

struct Ribbon {
  var lines: Int
  var width: CGFloat
  var gap: CGFloat
  var box = CGRect(x: 242, y: 252, width: 540, height: 520)
  var band: CGFloat { CGFloat(lines) * width + CGFloat(lines - 1) * gap }

  /// Up the left stem, over, down the diagonal, under and up the right stem (y is up).
  func path() -> CGPath {
    let all = CGMutablePath()
    let top = CGPoint(x: box.minX + band, y: box.maxY - band)
    let foot = CGPoint(x: box.maxX - band, y: box.minY + band)
    let along = atan2(foot.y - top.y, foot.x - top.x)
    for i in 0..<lines {
      // A line on the outside of one fold is on the inside of the other.
      let inner = CGFloat(i) * (width + gap) + width / 2
      let outer = band - inner
      let turn = acos((outer + inner) / hypot(foot.x - top.x, foot.y - top.y))
      let line = CGMutablePath()
      line.move(to: CGPoint(x: top.x - outer, y: box.minY))
      line.addArc(center: top, radius: outer, startAngle: .pi, endAngle: along + turn, clockwise: true)
      line.addArc(
        center: foot, radius: inner, startAngle: along + turn + .pi, endAngle: 2 * .pi,
        clockwise: false)
      line.addLine(to: CGPoint(x: foot.x + inner, y: box.maxY))
      all.addPath(
        line.copy(strokingWithWidth: width, lineCap: .butt, lineJoin: .round, miterLimit: 1))
    }
    return all
  }
}

func ink(_ r: Ribbon, in part: CGRect) -> CGImage {
  bitmap { c in
    c.clip(to: part)
    c.setFillColor(white)
    c.addPath(r.path())
    c.fillPath()
  }
}

/// `image` blurred by nothing at height `from`, up to `radius` at height `to`.
func defocus(_ image: CGImage, from: CGFloat, to: CGFloat, radius: Float) -> CIImage {
  let ramp = CIFilter.smoothLinearGradient()
  ramp.point0 = CGPoint(x: 0, y: from)
  ramp.point1 = CGPoint(x: 0, y: to)
  ramp.color0 = .black
  ramp.color1 = .white
  let blur = CIFilter.maskedVariableBlur()
  blur.inputImage = CIImage(cgImage: image)
  blur.mask = ramp.outputImage!.cropped(to: canvas)
  blur.radius = radius
  return blur.outputImage!.cropped(to: canvas)
}

func save(_ image: CGImage, _ name: String) {
  let dir = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "assets/icon"
  let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])!
  try! png.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name))
}

func ground(_ c: CGContext) {
  c.setFillColor(black)
  c.addPath(tile)
  c.fillPath()
}

let radius: Float = 16  // of the blur at the very end
let reach: CGFloat = 200  // how far from the end it starts
let ribbon = Ribbon(lines: 4, width: 27, gap: 20)
let box = ribbon.box
// Each open end is blurred by itself, so nothing of it smears the fold beside it.
let half = ribbon.gap / 2
let left = CGRect(x: 0, y: 0, width: box.minX + ribbon.band + half, height: box.midY)
let right = CGRect(x: box.maxX - ribbon.band - half, y: box.midY, width: 512, height: 512)
let folds = bitmap { c in
  let whole = CGMutablePath()
  for part in [canvas, left, right] { whole.addRect(part) }
  c.addPath(whole)
  c.clip(using: .evenOdd)
  c.setFillColor(white)
  c.addPath(ribbon.path())
  c.fillPath()
}
let ci = CIContext(options: [.workingColorSpace: space])
let ends = [
  defocus(ink(ribbon, in: left), from: box.minY + reach, to: box.minY, radius: radius),
  defocus(ink(ribbon, in: right), from: box.maxY - reach, to: box.maxY, radius: radius),
].map { ci.createCGImage($0, from: canvas, format: .RGBA8, colorSpace: space)! }

save(
  bitmap { c in
    ground(c)
    c.addPath(tile)
    c.clip()
    for image in [folds] + ends { c.draw(image, in: canvas) }
  }, "notvscode-1024.png")
for (side, small) in [
  (32, Ribbon(lines: 2, width: 52, gap: 36, box: CGRect(x: 224, y: 240, width: 576, height: 544))),
  (16, Ribbon(lines: 1, width: 104, gap: 0, box: CGRect(x: 224, y: 224, width: 576, height: 576))),
] {
  save(
    bitmap(side) { c in
      ground(c)
      c.setFillColor(white)
      c.addPath(small.path())
      c.fillPath()
    }, "notvscode-\(side).png")
}
