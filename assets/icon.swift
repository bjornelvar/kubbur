// Draws the app icon, a cube (kubbur) cut into a K around a cursor, as a 1024 px PNG:
//   swiftc -O assets/icon.swift -o /tmp/icon && /tmp/icon icon.png
// assets/Kubbur.icns is made from it with sips and iconutil.
import AppKit
import simd

typealias V = SIMD3<Double>
/// A convex solid: inside every plane (normal, distance).
struct Solid { var planes: [(V, Double)]; var color: V }

func box(_ a: V, _ b: V, _ color: V) -> Solid {
    Solid(planes: [(V(1, 0, 0), b.x), (V(-1, 0, 0), -a.x), (V(0, 1, 0), b.y), (V(0, -1, 0), -a.y), (V(0, 0, 1), b.z), (V(0, 0, -1), -a.z)], color: color)
}
/// A convex outline in x and z, clockwise, pulled through the whole depth.
func prism(_ p: [(Double, Double)], _ color: V) -> Solid {
    var planes = [(V(0, 1, 0), 3.0), (V(0, -1, 0), 0.0)]
    for i in p.indices {
        let (a, b) = (p[i], p[(i + 1) % p.count])
        let n = simd_normalize(V(-(b.1 - a.1), 0, b.0 - a.0))
        planes.append((n, simd_dot(n, V(a.0, 0, a.1))))
    }
    return Solid(planes: planes, color: color)
}

let silver = V(0.84, 0.85, 0.87)
let upper = [(1.16, 1.57), (2.02, 3.0), (3.0, 3.0), (3.0, 2.22), (1.95, 1.57)]
let solids = [
    box(V(0, 0, 0), V(0.95, 3, 3), silver),
    prism(upper, silver),
    prism(upper.reversed().map { ($0.0, 3 - $0.1) }, silver),
    box(V(0.5, 0.3, 0.3), V(2.7, 2.8, 2.8), V(0.10, 0.13, 0.17)),
]
let glow = V(0.62, 0.88, 1.0)
let lamp = V(2.92, 1.5, 1.42)

func hit(_ o: V, _ d: V) -> (t: Double, n: V, s: Int)? {
    var best: (t: Double, n: V, s: Int)?
    for (i, solid) in solids.enumerated() {
        var (near, far, normal) = (-1e9, 1e9, V())
        for (n, w) in solid.planes {
            let (slope, room) = (simd_dot(n, d), w - simd_dot(n, o))
            if abs(slope) < 1e-12 { if room < 0 { near = 1e9 }; continue }
            let t = room / slope
            if slope < 0 { if t > near { (near, normal) = (t, n) } } else { far = min(far, t) }
        }
        if near < far, near > 1e-6, near < (best?.t ?? 1e9) { best = (near, normal, i) }
    }
    return best
}

/// Directions over a half sphere, the same for every point so that there is no noise.
let sky: [V] = (0..<96).map { i in
    let (z, a) = (1 - (Double(i) + 0.5) / 96 * 2, Double(i) * 2.399963)
    let r = (1 - z * z).squareRoot()
    return V(r * cos(a), r * sin(a), z)
}

func shade(_ o: V, _ d: V) -> V? {
    guard let h = hit(o, d) else { return nil }
    let p = o + d * h.t + h.n * 1e-4
    // The cursor, on the face of the core that looks out between the arms.
    if h.s == 3, h.n.x > 0.5, abs(p.y - 1.5) < 0.21, abs(p.z - 1.42) < 0.34 { return V(0.80, 0.95, 1.0) }
    let sun = simd_normalize(V(0.35, 0.75, 1.5))
    var light = V(repeating: 0.10)
    if simd_dot(h.n, sun) > 0, hit(p, sun) == nil { light += V(repeating: 0.62) * simd_dot(h.n, sun) }
    var (open, all) = (0.0, 0.0)
    for s in sky { let c = simd_dot(s, h.n); if c > 0 { all += c; if hit(p, s) == nil { open += c } } }
    light += V(0.40, 0.42, 0.45) * (open / all)
    let to = lamp - p
    let far = simd_length(to)
    let facing = simd_dot(h.n, to / far)
    if facing > 0, (hit(p, to / far)?.t ?? 1e9) > far - 0.01 { light += glow * (0.17 * facing / (0.10 + far * far)) }
    return solids[h.s].color * light
}

let size = 1024, fine = 3
let eye = simd_normalize(V(1, 1, 0.86))
let right = simd_normalize(V(1, -1, 0)), up = simd_cross(eye, right) * -1
let scale = 4.35 / 600.0
var pixels = [Float](repeating: 0, count: size * size * 4)
pixels.withUnsafeMutableBufferPointer { out in
    let base = UncheckedSendableBox(out.baseAddress!)
    DispatchQueue.concurrentPerform(iterations: size) { y in
        for x in 0..<size {
            var (sum, cover) = (V(), 0.0)
            for i in 0..<(fine * fine) {
                let u = (Double(x) + (Double(i % fine) + 0.5) / Double(fine) - 512) * scale
                let v = (512 - Double(y) - (Double(i / fine) + 0.5) / Double(fine)) * scale
                if let c = shade(V(1.5, 1.5, 1.5) + right * u + (up.z > 0 ? up : up * -1) * v + eye * 20, -eye) { sum += simd_clamp(c, V(), V(repeating: 1)); cover += 1 }
            }
            let n = Double(fine * fine), at = (y * size + x) * 4
            for k in 0..<3 { base.value[at + k] = Float(sum[k] / n) }
            base.value[at + 3] = Float(cover / n)
        }
    }
}
struct UncheckedSendableBox: @unchecked Sendable { let value: UnsafeMutablePointer<Float>; init(_ v: UnsafeMutablePointer<Float>) { value = v } }

let srgb = CGColorSpace(name: CGColorSpace.sRGB)!
let bytes = pixels.map { UInt8(max(0, min(255, $0 * 255 + 0.5))) }
let cube = CGImage(width: size, height: size, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: size * 4, space: srgb,
    bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue), provider: CGDataProvider(data: Data(bytes) as CFData)!,
    decode: nil, shouldInterpolate: true, intent: .defaultIntent)!

let page = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0, space: srgb, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
func color(_ hex: Int, _ a: CGFloat = 1) -> CGColor {
    CGColor(srgbRed: CGFloat(hex >> 16) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: a)
}
// Apple's icon shape: 824 of 1024, with a soft shadow.
let tile = CGPath(roundedRect: CGRect(x: 100, y: 100, width: 824, height: 824), cornerWidth: 186, cornerHeight: 186, transform: nil)
page.saveGState()
page.setShadow(offset: CGSize(width: 0, height: -10), blur: 24, color: color(0, 0.35))
page.addPath(tile); page.setFillColor(color(0x15181c)); page.fillPath()
page.restoreGState()
page.saveGState()
page.addPath(tile); page.clip()
page.drawLinearGradient(CGGradient(colorsSpace: srgb, colors: [color(0x2b333d), color(0x101316)] as CFArray, locations: [0, 1])!,
    start: CGPoint(x: 512, y: 924), end: CGPoint(x: 512, y: 100), options: [])
page.setShadow(offset: CGSize(width: 0, height: -14), blur: 40, color: color(0, 0.6))
page.draw(cube, in: CGRect(x: 0, y: 0, width: size, height: size))
page.restoreGState()
page.addPath(tile); page.setStrokeColor(color(0xffffff, 0.10)); page.setLineWidth(3); page.strokePath()
let png = NSBitmapImageRep(cgImage: page.makeImage()!).representation(using: .png, properties: [:])!
try! png.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
