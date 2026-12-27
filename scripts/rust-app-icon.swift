// Puts a mark on the app icon, so "MARVIN Rust" is told from MARVIN at a
// glance: rust-app-icon.swift <AppIcon.icns> <out.iconset>
import AppKit

let arguments = CommandLine.arguments
guard arguments.count == 3, let source = NSImage(contentsOfFile: arguments[1]) else {
    FileHandle.standardError.write("usage: rust-app-icon <icns> <iconset>\n".data(using: .utf8)!)
    exit(2)
}
let out = URL(fileURLWithPath: arguments[2], isDirectory: true)
try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)

for (points, scale) in [16, 32, 128, 256, 512].flatMap({ [($0, 1), ($0, 2)] }) {
    let side = points * scale
    guard let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: side, pixelsHigh: side, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0),
        let context = NSGraphicsContext(bitmapImageRep: bitmap) else { exit(1) }
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = context
    let s = CGFloat(side)
    source.draw(in: NSRect(x: 0, y: 0, width: s, height: s))
    // A rust-orange disc with an R, lower right.
    let disc = NSRect(x: s * 0.50, y: s * 0.04, width: s * 0.46, height: s * 0.46)
    NSColor(srgbRed: 0.80, green: 0.33, blue: 0.10, alpha: 1).setFill()
    NSBezierPath(ovalIn: disc).fill()
    let letter = NSAttributedString(string: "R", attributes: [
        .font: NSFont.systemFont(ofSize: s * 0.32, weight: .heavy),
        .foregroundColor: NSColor.white,
    ])
    let size = letter.size()
    letter.draw(at: NSPoint(x: disc.midX - size.width / 2, y: disc.midY - size.height / 2))
    NSGraphicsContext.restoreGraphicsState()
    let suffix = scale == 2 ? "@2x" : ""
    guard let png = bitmap.representation(using: .png, properties: [:]) else { exit(1) }
    try png.write(to: out.appendingPathComponent("icon_\(points)x\(points)\(suffix).png"))
}
