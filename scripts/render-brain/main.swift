// Draws the brain into image files, for the README.
//
// It compiles the app's own shader, simulation, profiles and colours (see
// render.sh), so the picture is the app's. Only the wiring below is separate:
// the app draws into a window at the speed of the display, this draws into a
// texture with a fixed time step. The render passes follow
// `BrainMetalRenderer.draw(in:)` in macos/MARVIN/BrainMetalView.swift; when
// that function changes, change `Stage.step` too.

import AppKit
import CoreText
import ImageIO
import Metal
import UniformTypeIdentifiers

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("render-brain: \(message)\n".utf8))
    exit(1)
}

// MARK: - Arguments

struct Options {
    var out = ""
    /// The states in order, with the seconds each one lasts.
    var script: [(state: BrainState, seconds: Double)] = []
    /// Side of the square the brain is drawn in, in pixels. The sphere takes
    /// two thirds of it, as in the app.
    var side = 640
    /// Side of the centre square that is kept.
    var crop = 480
    var fps = 15
    /// Seconds run before the first frame, so that the field has settled.
    var settle = 4.0
    /// Seconds in which the end of the clip turns into its start.
    var join = 0.8
    /// Pixels per point of the caption; 0 draws none.
    var captionScale = 0.0
    /// Corner radius of the panel behind the brain, in pixels.
    var radius = 14.0
    /// Clear pixels above the panel. A table on GitHub pads its cells less above
    /// than at the sides; this evens it out.
    var above = 0
}

func parse(_ arguments: [String]) -> Options {
    var o = Options()
    var rest = arguments.makeIterator()
    while let flag = rest.next() {
        guard let value = rest.next() else { fail("\(flag) needs a value") }
        func number() -> Double { Double(value) ?? { fail("\(flag): \(value) is not a number") }() }
        switch flag {
        case "--out": o.out = value
        case "--side": o.side = Int(number())
        case "--crop": o.crop = Int(number())
        case "--fps": o.fps = Int(number())
        case "--settle": o.settle = number()
        case "--join": o.join = number()
        case "--caption": o.captionScale = number()
        case "--radius": o.radius = number()
        case "--above": o.above = Int(number())
        case "--script":
            o.script = value.split(separator: ",").map { part in
                let pair = part.split(separator: ":")
                guard pair.count == 2, let state = BrainState(rawValue: String(pair[0])),
                      let seconds = Double(pair[1]) else { fail("cannot read \(part)") }
                return (state, seconds)
            }
        default: fail("unknown option \(flag)")
        }
    }
    guard !o.out.isEmpty, !o.script.isEmpty else { fail("--out and --script are required") }
    guard o.crop <= o.side, 60 % o.fps == 0 else { fail("--crop fits in --side, and --fps divides 60") }
    return o
}

// MARK: - Drawing

@MainActor
final class Stage {
    private let side: Int
    private let queue: MTLCommandQueue
    private let simulation: BrainGPUSimulation
    private let particles: MTLRenderPipelineState
    private let fade: MTLRenderPipelineState
    private let composite: MTLRenderPipelineState
    private let trail: MTLTexture
    private let target: MTLTexture
    private var transition: BrainTransition
    private(set) var state: BrainState
    private var clear = true

    init(side: Int, state: BrainState) {
        guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue() else {
            fail("no Metal device")
        }
        let library: MTLLibrary
        do { library = try device.makeLibrary(source: brainMetalShaderSource, options: nil) } catch {
            fail("the shader does not compile: \(error)")
        }
        guard let simulation = BrainGPUSimulation(device: device, library: library) else {
            fail("the simulation does not start")
        }

        func pipeline(_ vertex: String, _ fragment: String, from source: MTLBlendFactor?) -> MTLRenderPipelineState {
            let d = MTLRenderPipelineDescriptor()
            d.vertexFunction = library.makeFunction(name: vertex)
            d.fragmentFunction = library.makeFunction(name: fragment)
            let c = d.colorAttachments[0]!
            c.pixelFormat = .bgra8Unorm
            if let source {
                c.isBlendingEnabled = true
                c.sourceRGBBlendFactor = source
                c.sourceAlphaBlendFactor = source
                c.destinationRGBBlendFactor = .oneMinusSourceAlpha
                c.destinationAlphaBlendFactor = .oneMinusSourceAlpha
            }
            do { return try device.makeRenderPipelineState(descriptor: d) } catch { fail("\(fragment): \(error)") }
        }
        func texture(_ storage: MTLStorageMode) -> MTLTexture {
            let d = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: .bgra8Unorm, width: side, height: side, mipmapped: false)
            d.usage = [.renderTarget, .shaderRead]
            d.storageMode = storage
            guard let t = device.makeTexture(descriptor: d) else { fail("no texture of \(side) pixels") }
            return t
        }

        self.side = side
        self.queue = queue
        self.simulation = simulation
        particles = pipeline("brain_particle_vs", "brain_particle_fs", from: .one)
        fade = pipeline("brain_full_vs", "brain_fade_fs", from: .zero)
        composite = pipeline("brain_full_vs", "brain_composite_fs", from: nil)
        trail = texture(.private)
        target = texture(.shared)
        transition = BrainTransition(initialState: state)
        self.state = state
        simulation.seedAllParticles(profile: BrainProfile.profile(for: state), sphereRadius: Float(side) / 3)
    }

    func show(_ next: BrainState, nowMs: Double) {
        transition.transition(to: next, nowMs: nowMs)
        state = next
    }

    /// One frame of the app: physics, trail and particles, then the copy to
    /// the picture (which also turns it the way the window shows it).
    func step(dt: Double, nowMs: Double) {
        guard let buffer = queue.makeCommandBuffer() else { fail("no command buffer") }
        let profile = transition.currentProfile(nowMs: nowMs)
        let size = SIMD2<Float>(Float(side), Float(side))
        let slice = simulation.step(commandBuffer: buffer, dt: dt, profile: profile,
                                    sphereRadius: Float(side) / 3, drawableSize: size)
        let mode: Int32 = state == .idle ? 1 : state == .error ? 2 : 0
        var uniforms = BrainUniforms(
            viewportPx: size, dotR: profile.dotR, dotA: profile.dotA, dim: profile.dim,
            chroma: profile.chroma, redMix: profile.redMix, dens: profile.dens, pulse: profile.pulse,
            palette: 1, mode: mode)
        var decay = SIMD4<Float>(0, 0, 0, 1 - min(0.99, max(0, profile.trail)))

        func pass(_ texture: MTLTexture, _ load: MTLLoadAction, _ body: (MTLRenderCommandEncoder) -> Void) {
            let d = MTLRenderPassDescriptor()
            d.colorAttachments[0].texture = texture
            d.colorAttachments[0].loadAction = load
            d.colorAttachments[0].storeAction = .store
            d.colorAttachments[0].clearColor = MTLClearColor(red: 0, green: 0, blue: 0, alpha: 0)
            guard let e = buffer.makeRenderCommandEncoder(descriptor: d) else { fail("no encoder") }
            body(e)
            e.endEncoding()
        }
        let bytes = MemoryLayout<BrainUniforms>.stride
        pass(trail, clear ? .clear : .load) { e in
            e.setRenderPipelineState(fade)
            e.setFragmentBytes(&decay, length: MemoryLayout<SIMD4<Float>>.stride, index: 0)
            e.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 6)
            e.setRenderPipelineState(particles)
            e.setVertexBuffer(simulation.instanceBuffer, offset: 0, index: 0)
            e.setVertexBytes(&uniforms, length: bytes, index: 1)
            e.setFragmentBytes(&uniforms, length: bytes, index: 0)
            e.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 6, instanceCount: slice.count)
        }
        pass(target, .clear) { e in
            e.setRenderPipelineState(composite)
            e.setFragmentTexture(trail, index: 0)
            e.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 6)
        }
        clear = false
        buffer.commit()
        buffer.waitUntilCompleted()
    }

    /// The centre `crop` pixels, premultiplied BGRA.
    func pixels(crop: Int) -> [UInt8] {
        var out = [UInt8](repeating: 0, count: crop * crop * 4)
        let edge = (side - crop) / 2
        target.getBytes(&out, bytesPerRow: crop * 4,
                        from: MTLRegionMake2D(edge, edge, crop, crop), mipmapLevel: 0)
        return out
    }
}

// MARK: - Files

let rgb = CGColorSpace(name: CGColorSpace.sRGB)!
let premultiplied = CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue

func color(_ hex: String) -> CGColor {
    let v = UInt32(hex, radix: 16)!
    return CGColor(srgbRed: Double(v >> 16 & 255) / 255, green: Double(v >> 8 & 255) / 255,
                   blue: Double(v & 255) / 255, alpha: 1)
}

/// The panel is GitHub's dark page, so there the brain stands free, and on a
/// light page it is a card. The brain is always the one of the dark theme.
let panel = color("0d1117")

/// The caption under the brain, as `BrainPaneView` sets it: "STATE" and the
/// state's name in the code font, in the secondary text colour. In points, with
/// the space below it.
let captionHeight = 52.0

func drawCaption(_ name: String, in context: CGContext, width: Int, scale: Double) {
    func line(_ text: String, size: Double, tracking: Double, baseline: Double) {
        let l = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [
            .font: NSFont.monospacedSystemFont(ofSize: size * scale, weight: .regular),
            .kern: tracking * scale,
            NSAttributedString.Key(kCTForegroundColorAttributeName as String): color(UIPalette.textSecondary.dark),
        ]))
        let w = CTLineGetTypographicBounds(l, nil, nil, nil) - tracking * scale
        context.textPosition = CGPoint(x: (Double(width) - w) / 2, y: baseline * scale)
        CTLineDraw(l, context)
    }
    line("STATE", size: UIType.detail, tracking: 2.5, baseline: 42)
    line(name, size: UIType.label, tracking: 0, baseline: 26)
}

func write(_ pixels: [UInt8], name: String, options o: Options, to url: URL) {
    let caption = Int(captionHeight * o.captionScale), crop = o.crop
    var data = pixels
    // What a trail leaves behind when it has faded (2 % and less) would tint the panel.
    for i in stride(from: 0, to: data.count, by: 4) where data[i + 3] <= 5 {
        for c in 0..<4 { data[i + c] = 0 }
    }
    guard let source = CGContext(data: &data, width: crop, height: crop, bitsPerComponent: 8,
                                 bytesPerRow: crop * 4, space: rgb, bitmapInfo: premultiplied),
          let brain = source.makeImage(),
          let canvas = CGContext(data: nil, width: crop, height: crop + caption + o.above, bitsPerComponent: 8,
                                 bytesPerRow: 0, space: rgb, bitmapInfo: premultiplied) else {
        fail("no drawing context")
    }
    let card = CGRect(x: 0, y: 0, width: crop, height: crop + caption)
    canvas.addPath(CGPath(roundedRect: card, cornerWidth: o.radius, cornerHeight: o.radius, transform: nil))
    canvas.clip()
    canvas.setFillColor(panel)
    canvas.fill(card)
    canvas.draw(brain, in: CGRect(x: 0, y: caption, width: crop, height: crop))
    if caption > 0 { drawCaption(name, in: canvas, width: crop, scale: o.captionScale) }
    guard let image = canvas.makeImage(),
          let file = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil) else {
        fail("cannot write \(url.path)")
    }
    CGImageDestinationAddImage(file, image, nil)
    guard CGImageDestinationFinalize(file) else { fail("cannot write \(url.path)") }
}

// MARK: - The clip

@MainActor
func render(_ o: Options) throws {
    let folder = URL(fileURLWithPath: o.out, isDirectory: true)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)

    let stage = Stage(side: o.side, state: o.script[0].state)
    let seconds = o.script.reduce(0) { $0 + $1.seconds }
    let frames = Int((seconds * Double(o.fps)).rounded())
    let joined = min(frames, Int((o.join * Double(o.fps)).rounded()))
    /// Frames drawn just before the clip starts. Its end dissolves into them, so
    /// the first frame follows the last one.
    var before: [[UInt8]] = []
    var starts: [(tick: Int, state: BrainState)] = []
    var clock = 0.0
    for part in o.script {
        starts.append((Int((clock * 60).rounded()), part.state))
        clock += part.seconds
    }

    let every = 60 / o.fps
    let first = -Int((max(o.settle, o.join) * 60).rounded())
    for tick in first..<(frames * every) {
        // The transition reads 0 as "none has started", so the clock starts at 1 s.
        let nowMs = Double(tick - first) * 1000 / 60 + 1000
        if let next = starts.first(where: { $0.tick == tick }), next.state != stage.state {
            stage.show(next.state, nowMs: nowMs)
        }
        // The app draws idle at 30 frames a second and everything else at 60; the
        // trail fades per frame, so the pace is part of the look.
        if stage.state != .idle {
            stage.step(dt: 1.0 / 60, nowMs: nowMs)
        } else if tick % 2 == 0 {
            stage.step(dt: 1.0 / 30, nowMs: nowMs)
        }
        guard tick % every == 0 else { continue }
        let frame = tick / every
        if frame < 0 {
            if frame >= -joined { before.append(stage.pixels(crop: o.crop)) }
            continue
        }
        var picture = stage.pixels(crop: o.crop)
        let intoJoin = frame - (frames - joined)
        if intoJoin >= 0, intoJoin < before.count {
            let w = Int(Double(intoJoin + 1) / Double(joined + 1) * 256)
            let start = before[intoJoin]
            for i in picture.indices {
                picture[i] = UInt8((Int(picture[i]) * (256 - w) + Int(start[i]) * w) >> 8)
            }
        }
        write(picture, name: stage.state.rawValue, options: o,
              to: folder.appendingPathComponent(String(format: "%04d.png", frame)))
    }
    print("\(frames) frames in \(o.out)")
}

let options = parse(Array(CommandLine.arguments.dropFirst()))
do {
    try MainActor.assumeIsolated { try render(options) }
} catch {
    fail("\(error)")
}
