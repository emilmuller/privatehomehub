// The Dock: how large everything in it is, what it looks like, and how it moves.
//
// The Dock is another program, so its layers can't be read. It tells where its icons are to programs that help people who
// can't see the screen, though, and that is exact and also true while they move.

import AppKit
import ApplicationServices
import ScreenCaptureKit

/// Where the Dock says that its icons are.
final class DockTiles: @unchecked Sendable {
    private var list: AXUIElement?

    init() {
        guard let dock = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.dock").first else { return }
        let inside = Self.read(AXUIElementCreateApplication(dock.processIdentifier), kAXChildrenAttribute) as? [AXUIElement]
        list = inside?.first { Self.read($0, kAXRoleAttribute) as? String == kAXListRole }
    }

    private static func read(_ what: AXUIElement, _ name: String) -> CFTypeRef? {
        var value: CFTypeRef?
        return AXUIElementCopyAttributeValue(what, name as CFString, &value) == .success ? value : nil
    }

    private static func frame(_ what: AXUIElement) -> CGRect {
        var (at, size) = (CGPoint.zero, CGSize.zero)
        if let value = read(what, kAXPositionAttribute) { AXValueGetValue(value as! AXValue, .cgPoint, &at) }
        if let value = read(what, kAXSizeAttribute) { AXValueGetValue(value as! AXValue, .cgSize, &size) }
        return CGRect(origin: at, size: size)
    }

    func all() -> [(name: String, frame: CGRect)] {
        guard let list, let tiles = Self.read(list, kAXChildrenAttribute) as? [AXUIElement] else { return [] }
        return tiles.map { (Self.read($0, kAXTitleAttribute) as? String ?? "-", Self.frame($0)) }
    }

    func bar() -> CGRect { list.map(Self.frame) ?? .zero }

    /// Opens the menu that a click with the right button on one of them does.
    func openMenu(of name: String) {
        guard let one = one(name) else { return }
        AXUIElementPerformAction(one, kAXShowMenuAction as CFString)
    }

    /// The menu that is open there, and what is in it.
    func menu(of name: String) -> [(name: String, frame: CGRect)] {
        guard let one = one(name), let menu = (Self.read(one, kAXChildrenAttribute) as? [AXUIElement])?.first else { return [] }
        let rows = Self.read(menu, kAXChildrenAttribute) as? [AXUIElement] ?? []
        return ([menu] + rows).map { (Self.read($0, kAXTitleAttribute) as? String ?? "-", Self.frame($0)) }
    }

    private func one(_ name: String) -> AXUIElement? {
        guard let list, let tiles = Self.read(list, kAXChildrenAttribute) as? [AXUIElement] else { return nil }
        return tiles.first { (Self.read($0, kAXTitleAttribute) as? String ?? "-") == name }
    }

    /// Every place that is new, for a while.
    func follow(for seconds: Double, since began: @escaping @Sendable () -> Double) -> Task<[String], Never> {
        Task.detached(priority: .high) {
            var (lines, before): ([String], String) = ([], "")
            let end = CACurrentMediaTime() + seconds
            while CACurrentMediaTime() < end {
                let at = CACurrentMediaTime()
                let now = Self.inWords(self.all().map(\.frame))
                if now != before {
                    lines.append("\(Int(((at - began()) * 1000).rounded())):\(now)")
                    before = now
                }
                usleep(4000)
            }
            return lines
        }
    }

    static func inWords(_ frames: [CGRect]) -> String {
        frames.map { "\(short($0.minX)),\(short($0.minY)),\(short($0.width)),\(short($0.height))" }.joined(separator: ";")
    }
}

/// What lies behind the Dock, so that it can be seen what its glass does with it.
@MainActor final class Behind: NSView {
    enum Kind: String, CaseIterable { case grey, white, black, stripes, colors }
    var kind = Kind.grey { didSet { needsDisplay = true } }

    override func draw(_: NSRect) {
        switch kind {
        case .grey: NSColor(srgbRed: 0.5, green: 0.5, blue: 0.5, alpha: 1).setFill(); bounds.fill()
        case .white: NSColor.white.setFill(); bounds.fill()
        case .black: NSColor.black.setFill(); bounds.fill()
        case .stripes:
            NSColor.white.setFill(); bounds.fill()
            NSColor.black.setFill()
            for x in stride(from: 0, to: bounds.width, by: 80) { NSRect(x: x, y: 0, width: 40, height: bounds.height).fill() }
            NSColor.red.setFill()
            for y in stride(from: 0, to: bounds.height, by: 60) { NSRect(x: 0, y: y, width: bounds.width, height: 4).fill() }
        case .colors:
            let colors: [NSColor] = [.systemRed, .systemYellow, .systemGreen, .systemBlue, .systemPurple]
            NSGradient(colors: colors)!.draw(in: bounds, angle: 0)
        }
    }
}

/// A sharp picture of a part of the screen, as text for the log.
@MainActor func photo(_ name: String, _ area: NSRect) async {
    let area = area.intersection(NSScreen.screens[0].frame)
    do {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: false)
        let main = CGMainDisplayID()
        guard let display = content.displays.first(where: { $0.displayID == main }) else { return say("  no screen for \(name)") }
        let settings = SCStreamConfiguration()
        let scale = NSScreen.screens[0].backingScaleFactor
        settings.sourceRect = fromTop(area)
        (settings.width, settings.height) = (Int(area.width * scale), Int(area.height * scale))
        settings.showsCursor = false
        settings.captureResolution = .best
        let image = try await SCScreenshotManager.captureImage(contentFilter: SCContentFilter(display: display, excludingWindows: []), configuration: settings)
        let bytes = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])!
        say("  picture \(name): \(bytes.base64EncodedString())")
    } catch {
        say("  no picture of \(name): \(error.localizedDescription)")
    }
}

/// A screen that is only in the memory and shows two pixels for each point, as the Macs do that people have. The one of the
/// Macs at GitHub shows only one, and that is not enough to measure something small.
@MainActor func sharpScreen() -> NSObject? {
    func make(_ name: String) -> NSObject? { (NSClassFromString(name) as? NSObject.Type)?.perform(Selector(("alloc")))?.takeUnretainedValue() as? NSObject }
    guard let descriptor = (NSClassFromString("CGVirtualDisplayDescriptor") as? NSObject.Type)?.init(),
          let settings = (NSClassFromString("CGVirtualDisplaySettings") as? NSObject.Type)?.init(),
          let emptyMode = make("CGVirtualDisplayMode"), let emptyScreen = make("CGVirtualDisplay") else {
        say("no screens in the memory")
        return nil
    }
    descriptor.setValue(DispatchQueue.main, forKey: "queue")
    descriptor.setValue("Sharp", forKey: "name")
    for (key, value) in [("maxPixelsWide", 3456), ("maxPixelsHigh", 2234), ("productID", 0x1234), ("vendorID", 0x3456), ("serialNum", 1)] {
        descriptor.setValue(value, forKey: key)
    }
    descriptor.setValue(NSValue(size: NSSize(width: 345, height: 223)), forKey: "sizeInMillimeters")
    typealias MakeMode = @convention(c) (NSObject, Selector, UInt32, UInt32, Double) -> NSObject?
    let makeMode = Selector(("initWithWidth:height:refreshRate:"))
    let mode = unsafeBitCast(emptyMode.method(for: makeMode), to: MakeMode.self)(emptyMode, makeMode, 1728, 1117, 60)
    typealias MakeScreen = @convention(c) (NSObject, Selector, NSObject) -> NSObject?
    let makeScreen = Selector(("initWithDescriptor:"))
    guard let screen = unsafeBitCast(emptyScreen.method(for: makeScreen), to: MakeScreen.self)(emptyScreen, makeScreen, descriptor), let mode else {
        say("this screen in the memory can't be made")
        return nil
    }
    settings.setValue(1, forKey: "hiDPI")
    settings.setValue([mode], forKey: "modes")
    typealias Apply = @convention(c) (NSObject, Selector, NSObject) -> Bool
    let apply = Selector(("applySettings:"))
    say("a screen in the memory: \(unsafeBitCast(screen.method(for: apply), to: Apply.self)(screen, apply, settings))")
    return screen
}

@MainActor func becomeMain(_ screen: NSObject) {
    guard let id = screen.value(forKey: "displayID") as? UInt32 else { return say("it has no number") }
    var change: CGDisplayConfigRef?
    CGBeginDisplayConfiguration(&change)
    let old = CGMainDisplayID()
    CGConfigureDisplayOrigin(change, id, 0, 0)
    CGConfigureDisplayOrigin(change, old, 1728, 0)
    say("the main screen was \(old) and becomes \(id): \(CGCompleteDisplayConfiguration(change, .forSession).rawValue)")
}

/// What the names of our other apps begin with, and where the one finds what to do.
let ours = "io.github.emilmuller"
let toldIn = "/private/tmp/told"

/// What this program is when it runs as one of the two apps in the Dock.
@MainActor func beOneOfOurs(_ name: String) {
    if name == "Slow" { sleep(5) }
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    var before = ""
    Timer.scheduledTimer(withTimeInterval: 0.02, repeats: true) { _ in
        let told = (try? String(contentsOfFile: toldIn, encoding: .utf8)) ?? ""
        guard name == "Other", told != before else { return }
        before = told
        MainActor.assumeIsolated {
            switch told {
            case "ask once": app.requestUserAttention(.informationalRequest)
            case "ask": app.requestUserAttention(.criticalRequest)
            default: app.dockTile.badgeLabel = told
            }
        }
    }
    app.run()
}

@MainActor func dock() async {
    func run(_ words: [String]) async {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        process.arguments = words
        try? process.run()
        await Task.detached { process.waitUntilExit() }.value
    }
    say("\nmay ask the Dock where its icons are: \(AXIsProcessTrusted())")
    let modes = CGDisplayCopyAllDisplayModes(CGMainDisplayID(), [kCGDisplayShowDuplicateLowResolutionModes: true] as CFDictionary) as? [CGDisplayMode] ?? []
    say("the screen can be \(Set(modes.map { "\($0.width)x\($0.height)@\($0.pixelWidth / max(1, $0.width))" }).sorted().joined(separator: " "))")
    var made: NSObject?
    if wanted.contains("sharp") {
        made = sharpScreen()
        await pause(3)
        if let made { becomeMain(made) }
        await pause(3)
    }
    defer { withExtendedLifetime(made) {} }
    let screen = NSScreen.screens[0].frame
    say("screens \(NSScreen.screens.map { "\($0.frame) at \($0.backingScaleFactor)" })")

    let back = NSWindow(contentRect: screen, styleMask: .borderless, backing: .buffered, defer: false)
    let behind = Behind(frame: NSRect(origin: .zero, size: screen.size))
    back.contentView = behind
    back.isReleasedWhenClosed = false
    back.orderFrontRegardless()

    // Two apps of ours, which are this program once more. One takes a while until it is open, because the icon jumps for as
    // long as that. The other one does what it is told in a file.
    func make(_ name: String) async -> String {
        let place = "/private/tmp/\(name).app"
        try? FileManager.default.removeItem(atPath: place)
        try? FileManager.default.createDirectory(atPath: place + "/Contents/MacOS", withIntermediateDirectories: true)
        try? FileManager.default.copyItem(atPath: Bundle.main.executablePath!, toPath: place + "/Contents/MacOS/\(name)")
        let about = ["CFBundleExecutable": name, "CFBundleIdentifier": "\(ours).\(name)", "CFBundleName": name, "CFBundlePackageType": "APPL"]
        (about as NSDictionary).write(toFile: place + "/Contents/Info.plist", atomically: true)
        await run(["codesign", "--force", "--sign", "-", place])
        return place
    }
    let (slow, other) = (await make("Slow"), await make("Other"))
    func tell(_ words: String) { try? words.write(toFile: toldIn, atomically: true, encoding: .utf8) }

    let names = ["Messages", "Calendar", "Photos", "Mail", "Notes", "Reminders", "Maps", "Weather", "Music"]
    func fill(_ size: Int, larger: Int?, _ apps: [String]) async -> DockTiles {
        let tiles = (apps.map { "/System/Applications/\($0).app" } + [slow, other]).map {
            "<dict><key>tile-data</key><dict><key>file-data</key><dict><key>_CFURLString</key><string>\($0)</string><key>_CFURLStringType</key><integer>0</integer></dict></dict></dict>"
        }
        for words in [["persistent-apps", "-array"] + tiles, ["persistent-others", "-array"], ["show-recents", "-bool", "false"], ["tilesize", "-int", "\(size)"],
                      ["magnification", "-bool", larger == nil ? "false" : "true"], ["largesize", "-int", "\(larger ?? 64)"]] {
            await run(["defaults", "write", "com.apple.dock"] + words)
        }
        await run(["killall", "Dock"])
        await pause(5)
        let dock = DockTiles()
        say("  bar \(dock.bar()), icons \(dock.all().map { "\($0.name) \($0.frame)" })")
        return dock
    }
    func dark(_ isDark: Bool) async {
        await run(["osascript", "-e", "tell application \"System Events\" to tell appearance preferences to set dark mode to \(isDark)"])
        await pause(1.5)
        say("  dark: \(NSApp.effectiveAppearance.name.rawValue)")
    }
    let away = NSPoint(x: screen.midX, y: screen.midY)
    func up(_ frame: CGRect) -> NSRect { NSRect(x: frame.minX, y: screen.height - frame.maxY, width: frame.width, height: frame.height) }
    func center(_ frame: CGRect) -> NSPoint { NSPoint(x: frame.midX, y: up(frame).midY) }
    func follow(_ name: String, _ dock: DockTiles, for seconds: Double = 0.8, _ action: @escaping @MainActor () async -> Void) async {
        nonisolated(unsafe) var began = CACurrentMediaTime()
        let all = dock.follow(for: seconds + 0.2) { began }
        await pause(0.1)
        began = CACurrentMediaTime()
        await action()
        say("  tiles \(name): \(await all.value.joined(separator: "|"))")
    }

    // The menu of an icon, and the one of the line between the apps and the trash, which is that of the whole bar.
    func menusOfIcons() async {
        for (size, larger) in [(64, nil), (64, 96)] as [(Int, Int?)] {
            say("\n--- Menus of the Dock with icons of \(size) that grow to \(larger ?? size)")
            tiles = await fill(size, larger: larger, names)
            for isDark in larger == nil ? [true, false] : [true] {
                await dark(isDark)
                for name in tiles.all().map(\.name).filter({ ["Calendar", "Mail"].contains($0) || $0.trimmingCharacters(in: .whitespaces).isEmpty }) {
                    guard let one = tiles.all().first(where: { $0.name == name }) else { continue }
                    move(to: center(one.frame))
                    await pause(0.8)
                    let grown = tiles.all().first { $0.name == name }!.frame
                    // It only comes back once the menu is gone.
                    let dock = tiles
                    Task.detached { dock.openMenu(of: name) }
                    await pause(1.5)
                    say("  icon \(name) \(grown), then \(tiles.all().first { $0.name == name }!.frame), menu \(tiles.menu(of: name).map { "\($0.name) \($0.frame)" })")
                    await photo("menu \(size) \(larger ?? size) \(isDark ? "dark" : "light") \(name.trimmingCharacters(in: .whitespaces).isEmpty ? "line" : name)", NSRect(x: up(grown).midX - 260, y: 0, width: 520, height: 420))
                    press(53)
                    await pause(0.6)
                    move(to: away)
                    await pause(0.6)
                }
            }
        }
    }

    var tiles = DockTiles()
    if wanted.contains("menus") {
        await menusOfIcons()
        return back.close()
    }

    say("\n--- Dock as it is on a new Mac")
    await run(["defaults", "delete", "com.apple.dock"])
    await run(["killall", "cfprefsd", "Dock"])
    await pause(6)
    await run(["defaults", "read", "com.apple.dock"])
    tiles = DockTiles()
    say("  bar \(tiles.bar()), icons \(tiles.all().map { "\($0.name) \($0.frame)" })")
    move(to: away)
    if let one = tiles.all().dropFirst(4).first {
        await follow("new Mac, pointer comes", tiles) { move(to: center(one.frame)) }
        await photo("new Mac", NSRect(x: 0, y: 0, width: screen.width, height: 200))
        await follow("new Mac, pointer leaves", tiles) { move(to: away) }
    }

    for size in [48, 64, 128] {
        say("\n--- Dock with icons of \(size)")
        tiles = await fill(size, larger: nil, size == 128 ? ["Mail", "Weather"] : names)
        let area = NSRect(x: 0, y: 0, width: screen.width, height: size == 128 ? 260 : 170)
        for isDark in [true, false] {
            await dark(isDark)
            for kind in Behind.Kind.allCases {
                behind.kind = kind
                move(to: away)
                await pause(0.7)
                await photo("dock \(size) \(isDark ? "dark" : "light") \(kind.rawValue)", area)
            }
            behind.kind = .grey
            // The name of an icon, over what is plain and over what is not.
            for (index, tile) in tiles.all().dropFirst(1).prefix(3).enumerated() {
                move(to: center(tile.frame))
                await pause(0.6)
                for kind in index == 0 ? [Behind.Kind.grey, .stripes] : [.grey] {
                    behind.kind = kind
                    await pause(0.4)
                    await photo("name \(size) \(isDark ? "dark" : "light") \(kind.rawValue) \(tile.name)", up(tile.frame).insetBy(dx: -90, dy: 0).union(up(tile.frame).offsetBy(dx: 0, dy: 70)))
                }
                behind.kind = .grey
            }
            move(to: away)
        }
        await dark(true)
        if let own = tiles.all().first(where: { $0.name == "Other" }) {
            await run(["open", "-g", other])
            await pause(1.5)
            for badge in ["1", "9", "12", "99", "99+", "1234", "New"] {
                tell(badge)
                await pause(0.7)
                await photo("badge \(size) \(badge)", up(own.frame).insetBy(dx: CGFloat(-size) * 0.6, dy: -12))
            }
            tell("")
            await run(["killall", "Other"])
        }
    }

    say("\n--- Dock, magnified")
    behind.kind = .grey
    for (size, larger) in [(48, 96), (48, 128), (64, 80)] {
        tiles = await fill(size, larger: larger, names)
        move(to: away)
        await pause(0.8)
        let still = tiles.all()
        say("  tiles \(size) \(larger) still: \(DockTiles.inWords(still.map(\.frame)))")
        guard still.count > 8 else { continue }
        let (from, to) = (still[4].frame, still[6].frame)
        // One after the other, and long enough at each that nothing moves anymore.
        for x in stride(from: from.midX, through: to.midX, by: 6) {
            move(to: NSPoint(x: x, y: center(from).y))
            await pause(x == from.midX ? 0.8 : 0.15)
            say("  tiles \(size) \(larger) at \(short(x)): \(DockTiles.inWords(tiles.all().map(\.frame)))")
        }
        await photo("magnified \(size) \(larger)", NSRect(x: 0, y: 0, width: screen.width, height: 260))
        // At the ends of the bar, and at other heights.
        for x in [still[0].frame.minX - 6, still[0].frame.midX, still[1].frame.midX, still[still.count - 1].frame.midX] {
            move(to: NSPoint(x: x, y: center(from).y))
            await pause(0.4)
            say("  tiles \(size) \(larger) at \(short(x)): \(DockTiles.inWords(tiles.all().map(\.frame)))")
        }
        for y in stride(from: 1.0, through: 160.0, by: 10) {
            move(to: NSPoint(x: from.midX, y: y))
            await pause(0.35)
            say("  tiles \(size) \(larger) at height \(short(y)): \(DockTiles.inWords(tiles.all().map(\.frame)))")
        }
        for y in stride(from: 160.0, through: 40.0, by: -10) {
            move(to: NSPoint(x: from.midX, y: 300))
            await pause(0.4)
            move(to: NSPoint(x: from.midX, y: y))
            await pause(0.35)
            say("  tiles \(size) \(larger) comes to height \(short(y)): \(DockTiles.inWords(tiles.all().map(\.frame)))")
        }
        move(to: away)
        await pause(0.8)
        await follow("\(size) \(larger) comes", tiles) { move(to: center(from)) }
        await follow("\(size) \(larger) goes on by three", tiles) { move(to: center(still[7].frame)) }
        await follow("\(size) \(larger) leaves", tiles) { move(to: away) }
        await follow("\(size) \(larger) comes and goes on", tiles, for: 1.6) {
            for step in 0...120 {
                move(to: NSPoint(x: still[1].frame.midX + (still[9].frame.midX - still[1].frame.midX) * CGFloat(step) / 120, y: center(from).y))
                await pause(0.008)
            }
        }
        await follow("\(size) \(larger) leaves before it has come", tiles) {
            move(to: away)
            await pause(0.4)
            move(to: center(from))
            await pause(0.06)
            move(to: away)
        }
        let area = NSRect(x: 0, y: 0, width: screen.width, height: 260)
        move(to: away)
        await pause(0.5)
        await step("Dock \(size) \(larger): the pointer comes", at: area, for: 0.8, wide: 780) { move(to: center(from)) }
        await step("Dock \(size) \(larger): the next icon", at: area, for: 0.8, wide: 780) { move(to: NSPoint(x: center(from).x + CGFloat(larger) * 0.9, y: center(from).y)) }
        await step("Dock \(size) \(larger): the pointer leaves", at: area, for: 0.8, wide: 780) { move(to: away) }
    }

    say("\n--- Dock, what else moves")
    tiles = await fill(64, larger: nil, names)
    let all = tiles.all()
    let narrow = up(all[3].frame).insetBy(dx: -70, dy: 0).union(up(all[4].frame).insetBy(dx: -70, dy: 0)).union(up(all[3].frame).offsetBy(dx: 0, dy: 60))
    move(to: away)
    await pause(0.6)
    await step("Dock name: comes", at: narrow, for: 0.8, wide: 300) { move(to: center(all[3].frame)) }
    await step("Dock name: of the next icon", at: narrow, for: 0.8, wide: 300) { move(to: center(all[4].frame)) }
    await step("Dock name: goes", at: narrow, for: 0.8, wide: 300) { move(to: away) }
    /// As people click: the button is only down for a moment. After half a second there would be a menu.
    @MainActor func click(_ at: NSPoint) {
        mouse(.leftMouseDown, at)
        Task {
            await pause(0.07)
            mouse(.leftMouseUp, at)
        }
    }
    func column(_ frame: CGRect) -> NSRect { up(frame).insetBy(dx: -4, dy: 0).union(up(frame).offsetBy(dx: 0, dy: 110)) }
    func every(_ seconds: Double) -> [Double] { stride(from: -0.05, to: seconds, by: 1.0 / 60).map { $0 } }
    if let one = all.first(where: { $0.name == "Slow" }) {
        move(to: center(one.frame))
        await pause(0.8)
        await step("Dock icon: pressed", at: column(one.frame), for: 0.25, times: every(0.25), wide: 200) { mouse(.leftMouseDown, center(one.frame)) }
        move(to: away)
        mouse(.leftMouseUp, away)
        await pause(1)
        move(to: center(one.frame))
        await pause(0.8)
        await step("Dock icon: opens slowly", at: column(one.frame), for: 8, times: every(8), wide: 200) { click(center(one.frame)) }
        await step("Dock icon: closes", at: column(one.frame), for: 1.5, times: every(1.5), wide: 200) {
            _ = Process.launchedProcess(launchPath: "/usr/bin/killall", arguments: ["Slow"])
        }
    }
    if let one = all.first(where: { $0.name == "Other" }) {
        move(to: center(one.frame))
        await pause(0.8)
        await step("Dock icon: opens at once", at: column(one.frame), for: 3, times: every(3), wide: 200) { click(center(one.frame)) }
        move(to: away)
        await run(["open", "-a", "Finder"])
        await pause(1.5)
        await step("Dock icon: a badge comes", at: column(one.frame), for: 1, times: every(1), wide: 200) { tell("3") }
        await step("Dock icon: a badge goes", at: column(one.frame), for: 1, times: every(1), wide: 200) { tell("") }
        await step("Dock icon: asks once", at: column(one.frame), for: 3, times: every(3), wide: 200) { tell("ask once") }
        await step("Dock icon: asks until somebody comes", at: column(one.frame), for: 6, times: every(6), wide: 200) { tell("ask") }
        await run(["killall", "Other"])
    }
    await menusOfIcons()
    back.close()
}
