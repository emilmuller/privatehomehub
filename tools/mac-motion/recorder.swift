// Writes down how something moves on a Mac.
//
// There are three ways to see it, because no single one sees everything:
// - every animation that is given to a layer, with its curve, as the system made it,
// - where the layers of this program and its windows are in each picture of the screen,
// - pictures of the screen itself, for what the window server and other programs do.

import AppKit
import QuartzCore
import ScreenCaptureKit

func say(_ text: String) {
    print(text)
    fflush(stdout)
}

func short(_ number: Double) -> String {
    if abs(number) < 0.0005 { return "0" }
    var text = String(format: abs(number) < 10 ? "%.3f" : "%.1f", number)
    while text.hasSuffix("0") { text.removeLast() }
    if text.hasSuffix(".") { text.removeLast() }
    return text
}

/// What an animation goes from or to, in words.
func inWords(_ value: Any?) -> String {
    guard let value else { return "-" }
    if CFGetTypeID(value as CFTypeRef) == CGColor.typeID {
        let color = value as! CGColor
        return "color(" + (color.components ?? []).map { short($0) }.joined(separator: " ") + ")"
    }
    if let number = value as? NSNumber { return short(number.doubleValue) }
    if let several = value as? [Any] { return "[" + several.prefix(40).map { inWords($0) }.joined(separator: ", ") + "]" }
    if let value = value as? NSValue {
        let type = String(cString: value.objCType)
        if type.contains("CATransform3D") {
            let m = value.caTransform3DValue
            return "scale(\(short(m.m11)) \(short(m.m22))) move(\(short(m.m41)) \(short(m.m42)))"
        }
        if type.contains("CGPoint") { return "(\(short(value.pointValue.x)) \(short(value.pointValue.y)))" }
        if type.contains("CGSize") { return "(\(short(value.sizeValue.width)) x \(short(value.sizeValue.height)))" }
        if type.contains("CGRect") {
            let r = value.rectValue
            return "(\(short(r.minX)) \(short(r.minY)) \(short(r.width)) x \(short(r.height)))"
        }
    }
    return String(String(describing: value).prefix(60))
}

func inWords(_ curve: CAMediaTimingFunction?) -> String {
    guard let curve else { return "linear" }
    var (a, b): ([Float], [Float]) = ([0, 0], [0, 0])
    curve.getControlPoint(at: 1, values: &a)
    curve.getControlPoint(at: 2, values: &b)
    return "bezier(" + (a + b).map { short(Double($0)) }.joined(separator: " ") + ")"
}

func inWords(_ animation: CAAnimation, inside: String = "") -> String {
    var words = "\(type(of: animation))"
    if let it = animation as? CAPropertyAnimation { words += " \(it.keyPath ?? "?")" }
    if let it = animation as? CASpringAnimation {
        words += " from \(inWords(it.fromValue)) to \(inWords(it.toValue)) spring(mass \(short(it.mass)) stiffness \(short(it.stiffness))"
        words += " damping \(short(it.damping)) velocity \(short(it.initialVelocity)))"
        words += " = perceptual \(short(it.perceptualDuration)) bounce \(short(it.bounce)), settles in \(short(it.settlingDuration))"
    } else if let it = animation as? CABasicAnimation {
        words += " from \(inWords(it.fromValue)) to \(inWords(it.toValue))"
        if it.byValue != nil { words += " by \(inWords(it.byValue))" }
    } else if let it = animation as? CAKeyframeAnimation {
        words += " through \(inWords(it.values)) at \(inWords(it.keyTimes)) curves [\((it.timingFunctions ?? []).map { inWords($0) }.joined(separator: ", "))]"
        words += " \(it.calculationMode.rawValue)"
    } else if let it = animation as? CATransition {
        words += " \(it.type.rawValue) \(it.subtype?.rawValue ?? "")"
    }
    words += ", \(short(animation.duration)) s \(inWords(animation.timingFunction))"
    if animation.beginTime != 0 {
        let begins = inside.isEmpty ? animation.beginTime - CACurrentMediaTime() : animation.beginTime
        words += ", begins after \(short(begins))"
    }
    if animation.speed != 1 { words += ", speed \(short(Double(animation.speed)))" }
    if (animation as? CAPropertyAnimation)?.isAdditive == true { words += ", additive" }
    if let group = animation as? CAAnimationGroup {
        for part in group.animations ?? [] { words += "\n        + " + inWords(part, inside: "group") }
    }
    return words
}


/// Every animation that this program gives to a layer.
final class Given: @unchecked Sendable {
    static let shared = Given()
    private let lock = NSLock()
    private var lines: [(String, Int)] = []
    private var began = 0.0
    var isOn = false

    func begin() {
        lock.withLock { (lines, began, isOn) = ([], CACurrentMediaTime(), true) }
    }

    func end() -> [String] {
        lock.withLock {
            isOn = false
            return lines.map { $0.1 > 1 ? "\($0.0)   (\($0.1) times)" : $0.0 }
        }
    }

    func note(_ animation: CAAnimation, _ key: String?, _ layer: CALayer) {
        guard isOn else { return }
        let words = "\(name(of: layer)) \(short(layer.bounds.width))x\(short(layer.bounds.height)) key \(key ?? "-"): \(inWords(animation))"
        lock.withLock {
            let line = "+\(short(((CACurrentMediaTime() - began) * 100).rounded() / 100)) \(words)"
            if let same = lines.lastIndex(where: { $0.0 == line }) { lines[same].1 += 1 } else { lines.append((line, 1)) }
        }
    }

    static func listen() {
        let theirs = class_getInstanceMethod(CALayer.self, #selector(CALayer.add(_:forKey:)))!
        let ours = class_getInstanceMethod(CALayer.self, #selector(CALayer.motion_add(_:forKey:)))!
        method_exchangeImplementations(theirs, ours)
    }
}

extension CALayer {
    @objc func motion_add(_ animation: CAAnimation, forKey key: String?) {
        Given.shared.note(animation, key, self)
        motion_add(animation, forKey: key)
    }
}

func name(of layer: CALayer) -> String {
    let own = String(describing: type(of: layer))
    guard let view = layer.delegate as? NSView else {
        return own + (layer.name.map { "'\($0)'" } ?? "")
    }
    return String(describing: type(of: view))
}

/// The private functions that say what the window server does with a window.
struct WindowServer {
    typealias Connection = @convention(c) () -> Int32
    typealias Alpha = @convention(c) (Int32, UInt32, UnsafeMutablePointer<Float>) -> Int32
    typealias Transform = @convention(c) (Int32, UInt32, UnsafeMutablePointer<CGAffineTransform>) -> Int32
    typealias Rect = @convention(c) (Int32, UInt32, UnsafeMutablePointer<CGRect>) -> Int32

    let connection: Int32
    let alpha: Alpha?
    let transform: Transform?
    let bounds: Rect?

    init() {
        let library = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight", RTLD_LAZY)
        func find<T>(_ name: String, _: T.Type) -> T? { dlsym(library, name).map { unsafeBitCast($0, to: T.self) } }
        connection = find("SLSMainConnectionID", Connection.self)?() ?? 0
        alpha = find("SLSGetWindowAlpha", Alpha.self)
        transform = find("SLSGetWindowTransform", Transform.self)
        bounds = find("SLSGetWindowBounds", Rect.self)
        say("window server: connection \(connection), alpha \(alpha != nil), transform \(transform != nil), bounds \(bounds != nil)")
    }
}

/// Where everything is in each picture.
@MainActor
final class Places: NSObject {
    private var link: CADisplayLink?
    private var began = 0.0
    private var seen: [String: [(Double, Double)]] = [:]
    private var order: [String] = []
    private let server = WindowServer()
    private(set) var ticks = 0

    func begin() {
        (began, seen, order, ticks) = (CACurrentMediaTime(), [:], [], 0)
        look()
        link = NSScreen.main!.displayLink(target: self, selector: #selector(tick))
        link?.add(to: .main, forMode: .common)
    }

    @objc private func tick() {
        ticks += 1
        look()
    }

    private func note(_ what: String, _ value: Double, _ at: Double) {
        guard value.isFinite else { return }
        if seen[what] == nil { order.append(what) }
        if let last = seen[what]?.last, abs(last.1 - value) < 0.0005 { return }
        seen[what, default: []].append((at, value))
    }

    private func look() {
        let at = CACurrentMediaTime() - began
        // A window that is closed has no number anymore, but it may still be on its way out.
        for window in NSApp.windows where window.windowNumber > 0 {
            let id = UInt32(truncatingIfNeeded: window.windowNumber)
            let title = "\(type(of: window))'\(window.title)'\(id)"
            var (alpha, transform, bounds) = (Float(1), CGAffineTransform.identity, CGRect.zero)
            if server.alpha?(server.connection, id, &alpha) == 0 { note("\(title) alpha", Double(alpha), at) }
            if server.transform?(server.connection, id, &transform) == 0 {
                note("\(title) transform a", transform.a, at)
                note("\(title) transform d", transform.d, at)
                note("\(title) transform tx", transform.tx, at)
                note("\(title) transform ty", transform.ty, at)
            }
            if server.bounds?(server.connection, id, &bounds) == 0 {
                note("\(title) x", bounds.minX, at)
                note("\(title) y", bounds.minY, at)
                note("\(title) w", bounds.width, at)
                note("\(title) h", bounds.height, at)
            }
            if window.isVisible, let layer = (window.contentView?.superview ?? window.contentView)?.layer {
                look(at: layer, title, at, 0)
            }
        }
    }

    private func look(at layer: CALayer, _ path: String, _ at: Double, _ depth: Int) {
        guard depth < 24 else { return }
        let it = layer.presentation() ?? layer
        let me = path + "/" + name(of: layer)
        note(me + " opacity", Double(it.opacity), at)
        note(me + " x", it.position.x, at)
        note(me + " y", it.position.y, at)
        note(me + " w", it.bounds.width, at)
        note(me + " h", it.bounds.height, at)
        note(me + " scroll x", it.bounds.minX, at)
        note(me + " scroll y", it.bounds.minY, at)
        note(me + " scale x", it.transform.m11, at)
        note(me + " scale y", it.transform.m22, at)
        note(me + " move x", it.transform.m41, at)
        note(me + " move y", it.transform.m42, at)
        note(me + " radius", it.cornerRadius, at)
        note(me + " shadow", Double(it.shadowOpacity), at)
        if let color = it.backgroundColor?.components, let alpha = color.last {
            note(me + " color", color.dropLast().reduce(0, +) / Double(max(1, color.count - 1)), at)
            note(me + " color alpha", alpha, at)
        }
        for filter in (it.filters ?? []).compactMap({ $0 as? NSObject }) {
            for input in ["inputRadius", "inputAmount"] {
                guard filter.responds(to: Selector(("inputKeys"))), let name = filter.value(forKey: "name") as? String,
                      let keys = filter.value(forKey: "inputKeys") as? [String], keys.contains(input),
                      let value = filter.value(forKey: input) as? NSNumber else { continue }
                note("\(me) \(name).\(input)", value.doubleValue, at)
            }
        }
        for (index, inner) in (layer.sublayers ?? []).enumerated() { look(at: inner, "\(me)[\(index)]", at, depth + 1) }
    }

    /// What was not the same all the time. What moves in the same way as something else is only counted.
    func end(most: Int) -> [String] {
        link?.invalidate()
        link = nil
        var same: [String: (String, Int)] = [:]
        var keys: [String] = []
        for what in order {
            guard let all = seen[what], all.count > 1 else { continue }
            let points = all.map { "\(Int(($0.0 * 1000).rounded())):\(short($0.1))" }.joined(separator: " ")
            let kind = what.split(separator: "/").last.map(String.init) ?? what
            let key = "\(kind.split(separator: " ").dropFirst().joined(separator: " ")) \(points)"
            if same[key] == nil {
                keys.append(key)
                same[key] = ("\(what.split(separator: "/").suffix(3).joined(separator: "/")): \(points)", 1)
            } else {
                same[key]!.1 += 1
            }
        }
        let lines = keys.map { same[$0]!.1 > 1 ? "\(same[$0]!.0)   (and \(same[$0]!.1 - 1) more)" : same[$0]!.0 }
        return Array(lines.prefix(most)) + (lines.count > most ? ["... \(lines.count - most) more"] : [])
    }
}

/// Pictures of a part of the screen.
final class Camera: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    struct Picture {
        let at: Double
        let width: Int
        let height: Int
        let bytes: [UInt8]
    }

    private let lock = NSLock()
    private var stream: SCStream?
    private var pictures: [Picture] = []
    private var isOn = false

    /// Looks at a part of the screen, with the origin at the top left.
    func begin(_ area: CGRect) async {
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: false)
            guard let display = content.displays.first else { return }
            let settings = SCStreamConfiguration()
            settings.sourceRect = area
            (settings.width, settings.height) = (Int(area.width), Int(area.height))
            settings.minimumFrameInterval = CMTime(value: 1, timescale: 120)
            settings.pixelFormat = kCVPixelFormatType_32BGRA
            settings.queueDepth = 8
            settings.showsCursor = false
            let stream = SCStream(filter: SCContentFilter(display: display, excludingWindows: []), configuration: settings, delegate: self)
            try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: DispatchQueue(label: "camera"))
            lock.withLock { (pictures, isOn) = ([], true) }
            try await stream.startCapture()
            self.stream = stream
        } catch {
            say("  no pictures: \(error.localizedDescription)")
        }
    }

    func stream(_: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of _: SCStreamOutputType) {
        guard lock.withLock({ isOn }), let image = buffer.imageBuffer else { return }
        let notes = CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]]
        guard let shown = notes?.first?[.displayTime] as? UInt64 else { return }
        CVPixelBufferLockBaseAddress(image, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(image, .readOnly) }
        let (width, height) = (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image))
        let row = CVPixelBufferGetBytesPerRow(image)
        guard let base = CVPixelBufferGetBaseAddress(image) else { return }
        var bytes = [UInt8](repeating: 0, count: width * height * 4)
        bytes.withUnsafeMutableBytes { to in
            for y in 0..<height { memcpy(to.baseAddress! + y * width * 4, base + y * row, width * 4) }
        }
        let picture = Picture(at: CMTimeGetSeconds(CMClockMakeHostTimeFromSystemUnits(shown)), width: width, height: height, bytes: bytes)
        lock.withLock { pictures.append(picture) }
    }

    func stream(_: SCStream, didStopWithError error: Error) {
        say("  the pictures stopped: \(error.localizedDescription)")
    }

    func end() async -> [Picture] {
        try? await stream?.stopCapture()
        stream = nil
        return lock.withLock {
            isOn = false
            defer { pictures = [] }
            return pictures
        }
    }

    /// How far each picture is on the way from the first to the last, over all that changes in between.
    static func progress(_ pictures: [Picture], since: Double) -> String {
        guard let first = pictures.first, let last = pictures.last, pictures.count > 2 else { return "\(pictures.count) pictures" }
        var way = 0.0
        let changes = stride(from: 0, to: first.bytes.count, by: 4).filter { abs(Int(first.bytes[$0 + 1]) - Int(last.bytes[$0 + 1])) > 3 }
        for at in changes { way += abs(Double(last.bytes[at + 1]) - Double(first.bytes[at + 1])) }
        guard way > 0 else { return "\(pictures.count) pictures, and the last is like the first" }
        return "\(pictures.count) pictures: " + pictures.map { picture in
            var gone = 0.0
            for at in changes {
                let (from, to) = (Double(first.bytes[at + 1]), Double(last.bytes[at + 1]))
                gone += (Double(picture.bytes[at + 1]) - from) * (to > from ? 1 : -1)
            }
            return "\(Int(((picture.at - since) * 1000).rounded())):\(short((gone / way * 1000).rounded() / 1000))"
        }.joined(separator: " ")
    }

    /// Where the thing is that comes or goes, in each picture, and how clearly it can be seen in the middle of that. All that
    /// is different from the picture without it counts, so what it lies on has to stay as it is.
    static func box(_ pictures: [Picture], since: Double) -> String? {
        guard let first = pictures.first, let last = pictures.last, pictures.count > 2 else { return nil }
        /// The middle of what is different is where most of it is, and its edges are where that ends.
        func place(_ picture: Picture, without empty: Picture) -> (x: Int, y: Int, w: Int, h: Int)? {
            var (left, top, right, bottom) = (picture.width, picture.height, -1, -1)
            for y in 0..<picture.height {
                for x in 0..<picture.width {
                    let at = (y * picture.width + x) * 4
                    if abs(Int(picture.bytes[at + 1]) - Int(empty.bytes[at + 1])) > 5 {
                        (left, right, top, bottom) = (min(left, x), max(right, x), min(top, y), max(bottom, y))
                    }
                }
            }
            return right < 0 ? nil : (left, top, right - left + 1, bottom - top + 1)
        }
        let (atFirst, atLast) = (place(last, without: first), place(first, without: last))
        guard atFirst != nil, atLast != nil else { return nil }
        func line(_ name: String, _ empty: Picture) -> String {
            var before = ""
            let all = pictures.compactMap { picture -> String? in
                let now = place(picture, without: empty).map { "\($0.x),\($0.y),\($0.w),\($0.h)" } ?? "-"
                guard now != before else { return nil }
                before = now
                return "\(Int(((picture.at - since) * 1000).rounded())):\(now)"
            }
            return "\(name) \(all.prefix(60).joined(separator: " "))"
        }
        return line("against the first", first) + "\n  box " + line("against the last", last)
    }

    /// The brightness of a few places in each picture, in the middle and at a quarter of each side.
    static func brightness(_ pictures: [Picture], since: Double) -> String {
        var before = ""
        return pictures.compactMap { picture -> String? in
            let now = [(2, 2), (1, 1), (3, 3), (1, 3), (3, 1)].map { across, down in
                let (x, y) = (picture.width * across / 4, picture.height * down / 4)
                return "\(picture.bytes[(y * picture.width + x) * 4 + 1])"
            }.joined(separator: ",")
            guard now != before else { return nil }
            before = now
            return "\(Int(((picture.at - since) * 1000).rounded())):\(now)"
        }.prefix(60).joined(separator: " ")
    }

    /// When something changed, so that the strip shows that and not how it stands still.
    static func changes(_ pictures: [Picture], since: Double, most: Int) -> [Double] {
        var times: [Double] = []
        for (before, picture) in zip(pictures, pictures.dropFirst()) {
            var different = 0
            for at in stride(from: 1, to: picture.bytes.count, by: 28) where abs(Int(picture.bytes[at]) - Int(before.bytes[at])) > 2 { different += 1 }
            if different > 6 { times.append(picture.at - since) }
        }
        if times.count > most {
            let step = Double(times.count - 1) / Double(most - 1)
            times = (0..<most).map { times[Int((Double($0) * step).rounded())] }
        }
        return [-0.05] + times
    }

    /// Some of the pictures beside each other, as text for the log.
    static func strip(_ pictures: [Picture], since: Double, times: [Double], width: Int) -> String? {
        let chosen = times.compactMap { time in pictures.last { $0.at - since <= time } ?? pictures.first }
        guard let one = chosen.first else { return nil }
        let scale = min(1, Double(width) / Double(one.width))
        let (w, h) = (Int(Double(one.width) * scale), Int(Double(one.height) * scale))
        let columns = max(1, 1600 / (w + 4))
        let rows = (chosen.count + columns - 1) / columns
        let space = CGColorSpace(name: CGColorSpace.sRGB)!
        let info = CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        guard let sheet = CGContext(data: nil, width: columns * (w + 4), height: rows * (h + 4), bitsPerComponent: 8, bytesPerRow: 0,
                                    space: space, bitmapInfo: info) else { return nil }
        sheet.interpolationQuality = .high
        for (index, picture) in chosen.enumerated() {
            let data = CGDataProvider(data: Data(picture.bytes) as CFData)!
            let image = CGImage(width: picture.width, height: picture.height, bitsPerComponent: 8, bitsPerPixel: 32,
                                bytesPerRow: picture.width * 4, space: space, bitmapInfo: CGBitmapInfo(rawValue: info), provider: data,
                                decode: nil, shouldInterpolate: true, intent: .defaultIntent)!
            let (column, line) = (index % columns, rows - 1 - index / columns)
            sheet.draw(image, in: CGRect(x: column * (w + 4), y: line * (h + 4), width: w, height: h))
        }
        let image = NSBitmapImageRep(cgImage: sheet.makeImage()!)
        return image.representation(using: .jpeg, properties: [.compressionFactor: 0.7])?.base64EncodedString()
    }
}

/// The Macs at GitHub show as little motion as they can. This turns it on, as it is on a new Mac.
func letItMove() {
    let library = dlopen("/System/Library/PrivateFrameworks/UniversalAccess.framework/UniversalAccess", RTLD_LAZY)
    typealias Set = @convention(c) (Bool) -> Void
    for name in ["UAReduceMotionSetEnabled", "UAReduceTransparencySetEnabled"] {
        guard let found = dlsym(library, name) else {
            say("no \(name)")
            continue
        }
        unsafeBitCast(found, to: Set.self)(false)
    }
}
