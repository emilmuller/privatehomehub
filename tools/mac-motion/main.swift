// Shows what macOS has, one after the other, and writes down how each of it moves. See recorder.swift.

import AppKit
import Quartz
import SwiftUI

@MainActor let places = MainActor.assumeIsolated { Places() }
let camera = Camera()
/// Only steps with one of these in their name, if there are any.
let wanted = CommandLine.arguments.dropFirst().map { $0.lowercased() }

@MainActor func pause(_ seconds: Double) async {
    try? await Task.sleep(for: .seconds(seconds))
}

/// Does something as an event of the app would, so that a menu can wait for its end in there.
@MainActor func perform(_ action: @escaping @MainActor () -> Void) {
    RunLoop.main.perform(inModes: [.common]) { MainActor.assumeIsolated(action) }
}

/// Turns a rectangle of the screen around, whose origin is at the bottom left for AppKit.
@MainActor func fromTop(_ area: NSRect) -> CGRect {
    let high = NSScreen.screens[0].frame.height
    return CGRect(x: area.minX.rounded(), y: (high - area.maxY).rounded(), width: area.width.rounded(), height: area.height.rounded())
}

/// Does something, and writes down what moves in the time after it. `at` is where pictures are taken.
@MainActor func step(
    _ name: String, at area: NSRect? = nil, for seconds: Double = 1.0, times: [Double]? = nil, wide: Int = 200, most: Int = 40,
    _ action: @escaping @MainActor () -> Void
) async {
    guard wanted.isEmpty || wanted.contains(where: { name.lowercased().contains($0) }) else {
        perform(action)
        await pause(0.4)
        return
    }
    say("\n=== \(name)")
    if let area { await camera.begin(fromTop(area.intersection(NSScreen.screens[0].frame))) }
    await pause(0.15)
    places.begin()
    Given.shared.begin()
    var began = 0.0
    perform {
        began = CACurrentMediaTime()
        action()
    }
    await pause(seconds)
    let given = Given.shared.end()
    let ticks = places.ticks
    for line in given.prefix(60) { say("  given \(line)") }
    if given.count > 60 { say("  given ... \(given.count - 60) more") }
    for line in places.end(most: most) { say("  moved \(line)") }
    say("  \(ticks) ticks")
    if area != nil {
        let pictures = await camera.end()
        say("  shown \(Camera.progress(pictures, since: began))")
        if let box = Camera.box(pictures, since: began) { say("  box \(box)") }
        say("  bright \(Camera.brightness(pictures, since: began))")
        let times = times ?? Camera.changes(pictures, since: began, most: name.hasPrefix("flyout") ? 40 : 20)
        say("  pictures of \(times.map { "\(Int(($0 * 1000).rounded()))" }.joined(separator: " "))")
        if let strip = Camera.strip(pictures, since: began, times: times, width: wide) { say("  strip \(name): \(strip)") }
    }
}

let hand = CGEventSource(stateID: .hidSystemState)

@MainActor func mouse(_ type: CGEventType, _ at: NSPoint, clicks: Int64 = 1) {
    let point = CGPoint(x: at.x, y: NSScreen.screens[0].frame.height - at.y)
    let event = CGEvent(mouseEventSource: hand, mouseType: type, mouseCursorPosition: point, mouseButton: .left)
    event?.setIntegerValueField(.mouseEventClickState, value: clicks)
    event?.post(tap: .cghidEventTap)
}

@MainActor func move(to at: NSPoint) {
    mouse(.mouseMoved, NSPoint(x: at.x - 1, y: at.y))
    mouse(.mouseMoved, at)
}

@MainActor func middle(of view: NSView) -> NSPoint {
    let inside = view.convert(view.bounds, to: nil)
    let on = view.window!.convertToScreen(inside)
    return NSPoint(x: on.midX, y: on.midY)
}

@MainActor func around(_ view: NSView, _ more: CGFloat = 12) -> NSRect {
    view.window!.convertToScreen(view.convert(view.bounds, to: nil)).insetBy(dx: -more, dy: -more)
}

/// Touches a control: over it, down, up, away.
@MainActor func touch(_ name: String, _ view: NSView, more: CGFloat = 12) async {
    let (at, area) = (middle(of: view), around(view, more))
    let away = NSPoint(x: area.maxX + 60, y: area.minY - 60)
    mouse(.mouseMoved, away)
    await pause(0.5)
    await step("\(name): pointer comes", at: area) { move(to: at) }
    await step("\(name): pressed", at: area) { mouse(.leftMouseDown, at) }
    await step("\(name): let go", at: area) { mouse(.leftMouseUp, at) }
    await step("\(name): pointer leaves", at: area) { move(to: away) }
}

@MainActor func makeWindow(_ title: String, _ size: NSSize, _ style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]) -> NSWindow {
    let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: style, backing: .buffered, defer: false)
    window.title = title
    window.isReleasedWhenClosed = false
    window.center()
    return window
}

final class Rows: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    var names = (1...12).map { "Row \($0)" }
    func numberOfRows(in _: NSTableView) -> Int { names.count }
    func tableView(_ table: NSTableView, viewFor _: NSTableColumn?, row: Int) -> NSView? {
        let cell = NSTableCellView()
        let text = NSTextField(labelWithString: names[row])
        text.frame = NSRect(x: 4, y: 2, width: 200, height: 18)
        cell.addSubview(text)
        return cell
    }
}

final class Tree: NSObject, NSOutlineViewDataSource, NSOutlineViewDelegate {
    let groups = ["First", "Second", "Third"]
    func outlineView(_: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int { item == nil ? groups.count : 4 }
    func outlineView(_: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        item == nil ? groups[index] as NSString : "\(item!) \(index)" as NSString
    }
    func outlineView(_: NSOutlineView, isItemExpandable item: Any) -> Bool { groups.contains(item as! String) }
    func outlineView(_: NSOutlineView, viewFor _: NSTableColumn?, item: Any) -> NSView? {
        let cell = NSTableCellView()
        let text = NSTextField(labelWithString: item as! String)
        text.frame = NSRect(x: 4, y: 2, width: 200, height: 18)
        cell.addSubview(text)
        return cell
    }
}

@MainActor func windows() async {
    let screen = NSScreen.screens[0].visibleFrame
    let size = NSSize(width: 560, height: 380)
    for (name, how) in [("document", NSWindow.AnimationBehavior.documentWindow), ("usual", .default), ("utility", .utilityWindow), ("alert", .alertPanel)] {
        let window = makeWindow("Window", size)
        window.animationBehavior = how
        let text = NSTextField(labelWithString: "A window with some words in it")
        text.frame = NSRect(x: 40, y: 200, width: 400, height: 40)
        text.font = .systemFont(ofSize: 24)
        window.contentView!.addSubview(text)
        let area = window.frame.insetBy(dx: -60, dy: -60)
        await step("window (\(name)) opens", at: area, most: 16) { window.makeKeyAndOrderFront(nil) }
        await step("window (\(name)) closes", at: area, most: 16) { window.close() }
    }
    let window = makeWindow("Window", size)
    window.makeKeyAndOrderFront(nil)
    await pause(0.6)
    say("resize time for all of the screen: \(window.animationResizeTime(screen))")
    await step("window zooms", at: screen, most: 16) { window.zoom(nil) }
    await step("window zooms back", at: screen, most: 16) { window.zoom(nil) }
    await step("window goes to the Dock", at: NSScreen.screens[0].frame, for: 1.4, wide: 300, most: 16) { window.miniaturize(nil) }
    await step("window comes from the Dock", at: NSScreen.screens[0].frame, for: 1.4, wide: 300, most: 16) { window.deminiaturize(nil) }
    let others = window.standardWindowButton(.closeButton)!
    await touch("window buttons", window.standardWindowButton(.miniaturizeButton)!, more: 30)
    _ = others
    await pause(1)
    window.close()
    let second = makeWindow("Another", size)
    second.makeKeyAndOrderFront(nil)
    await pause(0.6)
    await step("full screen begins", at: NSScreen.screens[0].frame, for: 1.6, wide: 300, most: 16) { second.toggleFullScreen(nil) }
    await pause(1)
    await step("full screen ends", at: NSScreen.screens[0].frame, for: 1.6, wide: 300, most: 16) { second.toggleFullScreen(nil) }
    await pause(1)
    let tab = makeWindow("New tab", size)
    second.tabbingMode = .preferred
    await step("window gets a second tab", at: second.frame, most: 40) { second.addTabbedWindow(tab, ordered: .above) }
    await step("the other tab is chosen", at: second.frame, most: 24) { second.makeKeyAndOrderFront(nil) }
    await step("second tab closes", at: second.frame, most: 40) { tab.close() }
    second.close()
}

@MainActor func dialogs() async {
    let window = makeWindow("Dialogs", NSSize(width: 640, height: 460))
    window.makeKeyAndOrderFront(nil)
    await pause(0.8)
    let area = window.frame.insetBy(dx: -20, dy: -20)

    let sheet = makeWindow("", NSSize(width: 360, height: 220), [.titled])
    let words = NSTextField(labelWithString: "A sheet")
    words.frame = NSRect(x: 40, y: 100, width: 200, height: 30)
    sheet.contentView!.addSubview(words)
    await step("sheet opens", at: area) { window.beginSheet(sheet) }
    await step("sheet closes", at: area) { window.endSheet(sheet) }

    let alert = NSAlert()
    alert.messageText = "Delete this photo?"
    alert.informativeText = "It stays in Recently Deleted for 30 days."
    alert.addButton(withTitle: "Delete")
    alert.addButton(withTitle: "Cancel")
    await step("alert on a window opens", at: area) { alert.beginSheetModal(for: window) }
    await step("alert on a window closes", at: area) { window.endSheet(alert.window) }

    let alone = NSAlert()
    alone.messageText = "Delete this photo?"
    await step("alert of the app opens", at: area) { alone.runModal() }
    await step("alert of the app closes", at: area) { NSApp.abortModal() }
    await pause(0.5)

    let button = NSButton(title: "More", target: nil, action: nil)
    button.frame = NSRect(x: 280, y: 200, width: 80, height: 30)
    window.contentView!.addSubview(button)
    for (name, edge) in [("below", NSRectEdge.minY), ("beside", .maxX)] {
        let popover = NSPopover()
        popover.behavior = .applicationDefined
        let inside = NSViewController()
        inside.view = NSView(frame: NSRect(x: 0, y: 0, width: 240, height: 140))
        let text = NSTextField(labelWithString: "A popover \(name)")
        text.frame = NSRect(x: 30, y: 60, width: 180, height: 20)
        inside.view.addSubview(text)
        popover.contentViewController = inside
        await step("popover \(name) opens", at: area, most: 60) { popover.show(relativeTo: button.bounds, of: button, preferredEdge: edge) }
        await step("popover \(name) gets larger", at: area, most: 60) { popover.contentSize = NSSize(width: 300, height: 180) }
        await step("popover \(name) closes", at: area, most: 60) { popover.performClose(nil) }
    }
    window.close()
}

/// Somebody clicks there.
@MainActor func click(_ at: NSPoint) {
    mouse(.leftMouseDown, at)
    mouse(.leftMouseUp, at)
}

/// Something small with a field and a button, as an app has it below what opens it. With real clicks, more than once,
/// because the first time is always slower, and with every picture in its full size.
@MainActor final class Flyouts: NSObject, NSToolbarDelegate {
    let popover = NSPopover()
    let button = NSButton(title: "Add birthday", target: nil, action: nil)
    let opens = NSToolbarItem(itemIdentifier: .init("opens"))
    let menu = NSMenuToolbarItem(itemIdentifier: .init("menu"))

    override init() {
        super.init()
        let content = NSViewController()
        content.view = NSView(frame: NSRect(x: 0, y: 0, width: 264, height: 68))
        let name = NSTextField(labelWithString: "Birthday")
        name.frame = NSRect(x: 12, y: 40, width: 200, height: 18)
        let field = NSTextField(frame: NSRect(x: 12, y: 10, width: 176, height: 26))
        field.placeholderString = "3 May 2014"
        field.bezelStyle = .roundedBezel
        let save = NSButton(title: "Save", target: nil, action: nil)
        save.frame = NSRect(x: 194, y: 8, width: 60, height: 30)
        for part in [name, field, save] { content.view.addSubview(part) }
        popover.contentViewController = content
        popover.behavior = .transient
        for (item, name, sign) in [(opens, "Opens", "plus"), (menu as NSToolbarItem, "Menu", "ellipsis")] {
            item.label = name
            item.image = NSImage(systemSymbolName: sign, accessibilityDescription: name)
            item.isBordered = true
        }
        (button.target, button.action) = (self, #selector(below))
        (opens.target, opens.action) = (self, #selector(fromBar))
        let offers = NSMenu()
        for name in ["Rename", "Copy", "Move", "Delete"] { offers.addItem(withTitle: name, action: #selector(nothing), keyEquivalent: "") }
        menu.menu = offers
    }

    @objc func nothing() {}
    @objc func below() { popover.show(relativeTo: button.bounds, of: button, preferredEdge: .maxY) }
    @objc func fromBar() { popover.show(relativeTo: opens) }

    func toolbarAllowedItemIdentifiers(_: NSToolbar) -> [NSToolbarItem.Identifier] { toolbarDefaultItemIdentifiers(NSToolbar()) }
    func toolbarDefaultItemIdentifiers(_: NSToolbar) -> [NSToolbarItem.Identifier] {
        [.flexibleSpace, opens.itemIdentifier, .space, menu.itemIdentifier]
    }
    func toolbar(_: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier, willBeInsertedIntoToolbar _: Bool) -> NSToolbarItem? {
        id == opens.itemIdentifier ? opens : menu
    }
}

@MainActor func flyouts() async {
    let window = makeWindow("Flyouts", NSSize(width: 640, height: 400))
    let (bar, inside) = (NSToolbar(identifier: "flyouts"), Flyouts())
    bar.delegate = inside
    bar.displayMode = .iconOnly
    window.toolbar = bar
    window.toolbarStyle = .unified
    inside.button.frame = NSRect(x: 260, y: 300, width: 120, height: 30)
    window.contentView!.addSubview(inside.button)
    window.makeKeyAndOrderFront(nil)
    await pause(1)
    let away = NSPoint(x: window.frame.minX + 60, y: window.frame.minY + 60)
    let from = middle(of: inside.button)
    let below = NSRect(x: from.x - 170, y: from.y - 135, width: 340, height: 160)
    for time in ["first", "second", "third"] {
        await step("flyout opens, \(time)", at: below, wide: 340, most: 60) { click(from) }
        await step("flyout closes, \(time)", at: below, wide: 340, most: 60) { click(away) }
    }
    let items = window.contentView!.superview!.views(named: "ToolbarItemViewer")
    let top = NSRect(x: window.frame.maxX - 300, y: window.frame.maxY - 190, width: 320, height: 190)
    func place(of item: NSToolbarItem) -> NSPoint? {
        items.first { $0.value(forKey: "item") as? NSToolbarItem === item }.map { middle(of: $0) }
    }
    guard let first = place(of: inside.opens), let last = place(of: inside.menu) else { return say("the bar has no buttons") }
    for time in ["first", "second"] {
        await step("flyout of the bar opens, \(time)", at: top, wide: 320, most: 60) { click(first) }
        await step("flyout of the bar closes, \(time)", at: top, wide: 320, most: 60) { click(away) }
        await step("flyout menu of the bar opens, \(time)", at: top, wide: 320, most: 60) { click(last) }
        await step("flyout menu of the bar closes, \(time)", at: top, wide: 320, most: 60) { click(away) }
    }
    window.close()
}

@MainActor func menus() async {
    let window = makeWindow("Menus", NSSize(width: 640, height: 460))
    window.makeKeyAndOrderFront(nil)
    let popup = NSPopUpButton(frame: NSRect(x: 240, y: 230, width: 160, height: 30))
    popup.addItems(withTitles: ["Every day", "Every week", "Every month", "Every year"])
    window.contentView!.addSubview(popup)
    let pull = NSPopUpButton(frame: NSRect(x: 240, y: 330, width: 160, height: 30), pullsDown: true)
    pull.addItems(withTitles: ["Actions", "Copy", "Move", "Delete"])
    window.contentView!.addSubview(pull)
    await pause(0.8)
    let area = window.frame

    let menu = NSMenu()
    for title in ["Open", "Open With", "Copy", "Rename", "Move to Trash"] { menu.addItem(withTitle: title, action: #selector(NSText.copy(_:)), keyEquivalent: "") }
    let more = NSMenu()
    for title in ["Photos", "Preview", "Other"] { more.addItem(withTitle: title, action: #selector(NSText.copy(_:)), keyEquivalent: "") }
    menu.item(at: 1)!.submenu = more
    menu.autoenablesItems = false
    let place = window.contentView!
    await step("menu opens", at: area, most: 60) { menu.popUp(positioning: nil, at: NSPoint(x: 80, y: 400), in: place) }
    let row = window.convertPoint(toScreen: NSPoint(x: 120, y: 372))
    await step("menu: the pointer comes to a row", at: area) { move(to: row) }
    await step("menu: the pointer goes on to the next row", at: area) { move(to: NSPoint(x: row.x, y: row.y - 24)) }
    await step("menu closes", at: area) { menu.cancelTracking() }
    await pause(0.4)

    await step("pop-up button opens", at: area, most: 60) { popup.performClick(nil) }
    await step("pop-up button closes", at: area, most: 60) { popup.menu!.cancelTracking() }
    await pause(0.4)
    await step("pull-down button opens", at: area, most: 60) { pull.performClick(nil) }
    let first = NSPoint(x: middle(of: pull).x, y: middle(of: pull).y - 36)
    move(to: first)
    await pause(0.4)
    await step("pull-down button: a row is chosen", at: area, most: 60) {
        mouse(.leftMouseDown, first)
        mouse(.leftMouseUp, first)
    }
    window.close()
}

@MainActor func controls() async {
    let window = makeWindow("Controls", NSSize(width: 760, height: 560))
    let content = window.contentView!
    func put<T: NSView>(_ view: T, _ x: Double, _ y: Double, _ width: Double, _ height: Double) -> T {
        view.frame = NSRect(x: x, y: y, width: width, height: height)
        content.addSubview(view)
        return view
    }
    let plain = put(NSButton(title: "Not now", target: nil, action: nil), 40, 480, 100, 32)
    let main = put(NSButton(title: "Save", target: nil, action: nil), 180, 480, 100, 32)
    main.keyEquivalent = "\r"
    let quiet = put(NSButton(title: "Quiet", target: nil, action: nil), 320, 480, 100, 32)
    quiet.isBordered = false
    let accessory = put(NSButton(title: "Bar", target: nil, action: nil), 460, 480, 100, 32)
    accessory.bezelStyle = .accessoryBarAction
    accessory.showsBorderOnlyWhileMouseInside = true
    let glass = put(NSButton(title: "Glass", target: nil, action: nil), 600, 480, 100, 32)
    glass.bezelStyle = .glass
    let toggle = put(NSSwitch(), 40, 420, 60, 28)
    let check = put(NSButton(checkboxWithTitle: "Check", target: nil, action: nil), 180, 420, 100, 24)
    let radio = put(NSButton(radioButtonWithTitle: "Radio", target: nil, action: nil), 320, 420, 100, 24)
    let parts = put(NSSegmentedControl(labels: ["Day", "Week", "Month"], trackingMode: .selectOne, target: nil, action: nil), 460, 416, 240, 32)
    parts.selectedSegment = 0
    let slider = put(NSSlider(value: 0.3, minValue: 0, maxValue: 1, target: nil, action: nil), 40, 360, 240, 28)
    let field = put(NSTextField(string: "A field"), 320, 360, 160, 26)
    let search = put(NSSearchField(), 520, 360, 180, 30)
    let progress = put(NSProgressIndicator(), 40, 310, 240, 20)
    progress.isIndeterminate = false
    progress.doubleValue = 20
    window.makeKeyAndOrderFront(nil)
    window.makeFirstResponder(nil)
    await pause(1)

    await touch("push button", plain)
    await touch("default button", main)
    await touch("button without a border", quiet)
    await touch("bar button", accessory)
    await touch("glass button", glass)
    await touch("switch", toggle, more: 20)
    await step("switch is turned off by the program", at: around(toggle, 20)) { toggle.animator().state = .off }
    await touch("checkbox", check)
    await touch("radio button", radio)
    let third = NSPoint(x: around(parts, 0).maxX - 30, y: middle(of: parts).y)
    await step("segments: the third is pressed", at: around(parts)) { mouse(.leftMouseDown, third) }
    await step("segments: let go", at: around(parts)) { mouse(.leftMouseUp, third) }
    let knob = NSPoint(x: around(slider, 0).minX + 76, y: middle(of: slider).y)
    await step("slider: the knob is pressed", at: around(slider, 20)) { mouse(.leftMouseDown, knob) }
    await step("slider: let go", at: around(slider, 20)) { mouse(.leftMouseUp, knob) }
    await step("field gets the focus", at: around(field, 20)) { window.makeFirstResponder(field) }
    await step("search field gets the focus", at: around(search, 20)) { window.makeFirstResponder(search) }
    await step("focus goes", at: around(search, 20)) { window.makeFirstResponder(nil) }
    await step("progress goes on", at: around(progress)) { progress.animator().doubleValue = 80 }
    plain.toolTip = "What this button does"
    let at = middle(of: plain)
    await step("tooltip comes", at: around(plain, 60), for: 3) { move(to: at) }
    await step("tooltip goes", at: around(plain, 60)) { move(to: NSPoint(x: at.x, y: at.y - 200)) }
    main.toolTip = "What the other one does"
    let both = around(plain, 60).union(around(main, 60))
    await pause(2)
    await step("tooltip comes again", at: both, for: 3) { move(to: at) }
    await step("tooltip of the next button", at: both, for: 3) { move(to: middle(of: main)) }
    await step("tooltip while the button is pressed", at: both) { mouse(.leftMouseDown, middle(of: main)) }
    mouse(.leftMouseUp, middle(of: main))
    window.close()
}

final class Bar: NSObject, NSToolbarDelegate, NSToolbarItemValidation {
    let names = ["one", "two", "three"].map { NSToolbarItem.Identifier($0) }
    func toolbarDefaultItemIdentifiers(_: NSToolbar) -> [NSToolbarItem.Identifier] { [names[0], names[1], .flexibleSpace, names[2], .init("find")] }
    func toolbarAllowedItemIdentifiers(_ bar: NSToolbar) -> [NSToolbarItem.Identifier] { toolbarDefaultItemIdentifiers(bar) }
    func validateToolbarItem(_: NSToolbarItem) -> Bool { true }
    @objc func nothing() {}
    func toolbar(_: NSToolbar, itemForItemIdentifier name: NSToolbarItem.Identifier, willBeInsertedIntoToolbar _: Bool) -> NSToolbarItem? {
        if name.rawValue == "find" { return NSSearchToolbarItem(itemIdentifier: name) }
        let item = NSToolbarItem(itemIdentifier: name)
        let picture = ["one": "square.and.arrow.up", "two": "trash", "three": "plus"][name.rawValue]!
        item.image = NSImage(systemSymbolName: picture, accessibilityDescription: nil)
        item.label = name.rawValue
        item.isBordered = true
        (item.target, item.action) = (self, #selector(nothing))
        return item
    }
}

@MainActor func bars() async {
    let window = makeWindow("Bar", NSSize(width: 760, height: 420))
    let (bar, inside) = (NSToolbar(identifier: "bar"), Bar())
    bar.delegate = inside
    window.toolbar = bar
    window.toolbarStyle = .unified
    window.makeKeyAndOrderFront(nil)
    await pause(1)
    // Its items are laid out by the system, so the pointer goes to where they are in the window.
    let top = NSRect(x: window.frame.minX, y: window.frame.maxY - 60, width: window.frame.width, height: 60)
    let items = window.contentView!.superview!.views(named: "ToolbarItemViewer")
    say("\nthe bar has \(items.map { "\(type(of: $0)) \($0.convert($0.bounds, to: nil))" })")
    let away = NSPoint(x: window.frame.midX, y: window.frame.midY)
    move(to: away)
    await pause(0.5)
    for (name, view) in [("first item of the bar", items.first), ("last button of the bar", items.dropLast().last)] {
        guard let view else { continue }
        let at = middle(of: view)
        await step("\(name): pointer comes", at: top, wide: 380) { move(to: at) }
        await step("\(name): pressed", at: top, wide: 380) { mouse(.leftMouseDown, at) }
        await step("\(name): let go", at: top, wide: 380) { mouse(.leftMouseUp, at) }
        await step("\(name): pointer leaves", at: top, wide: 380) { move(to: away) }
    }
    window.close()
}

extension NSView {
    func views(named name: String) -> [NSView] {
        subviews.flatMap { ("\(type(of: $0))".contains(name) ? [$0] : []) + $0.views(named: name) }
    }
}

/// What belongs to the system and not to an app: the Dock, notifications and Quick Look.
@MainActor func shell() async {
    let screen = NSScreen.screens[0].frame
    func run(_ words: [String]) {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        process.arguments = words
        try? process.run()
    }
    let file = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("picture.png")
    let picture = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 900, pixelsHigh: 600, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                                   isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: picture)
    NSGradient(colors: [.systemOrange, .systemBlue])!.draw(in: NSRect(x: 0, y: 0, width: 900, height: 600), angle: 40)
    NSGraphicsContext.current = nil
    try? picture.representation(using: .png, properties: [:])!.write(to: file)
    looker.file = file
    let window = makeWindow("Photo", NSSize(width: 420, height: 300))
    let small = NSImageView(frame: NSRect(x: 40, y: 100, width: 120, height: 80))
    small.image = NSImage(contentsOf: file)
    window.contentView!.addSubview(small)
    window.makeKeyAndOrderFront(nil)
    await pause(1)
    looker.from = around(small, 0)
    let panel = QLPreviewPanel.shared()!
    (panel.dataSource, panel.delegate) = (looker, looker)
    await step("photo opens from its small picture", at: screen, for: 1.4, wide: 300, most: 16) { panel.makeKeyAndOrderFront(nil) }
    await step("photo goes back", at: screen, for: 1.4, wide: 300, most: 16) { panel.orderOut(nil) }
    window.close()

    let corner = NSRect(x: screen.maxX - 420, y: screen.maxY - 260, width: 420, height: 260)
    await step("notification comes", at: corner, for: 3, wide: 260) { run(["osascript", "-e", "display notification \"What it says\" with title \"A notification\""]) }
    await step("notification goes by itself", at: corner, for: 7, wide: 260) {}

    for word in [["magnification", "-bool", "true"], ["largesize", "-int", "110"], ["tilesize", "-int", "56"], ["autohide", "-bool", "false"]] {
        run(["defaults", "write", "com.apple.dock"] + word)
    }
    await pause(1)
    run(["killall", "Dock"])
    await pause(5)
    let below = NSRect(x: 0, y: 0, width: screen.width, height: 200)
    let middle = NSPoint(x: screen.midX, y: 36)
    move(to: NSPoint(x: screen.midX, y: 400))
    await pause(0.5)
    await step("Dock: the pointer comes", at: below, wide: 512) { move(to: middle) }
    await step("Dock: the pointer goes on by half an icon", at: below, wide: 512) { move(to: NSPoint(x: middle.x + 28, y: middle.y)) }
    await step("Dock: the pointer goes on by three icons", at: below, wide: 512) { move(to: NSPoint(x: middle.x + 196, y: middle.y)) }
    await step("Dock: the pointer leaves", at: below, wide: 512) { move(to: NSPoint(x: screen.midX, y: 400)) }
}

let command = CGEventFlags.maskCommand

@MainActor func press(_ key: CGKeyCode, _ flags: CGEventFlags = []) {
    for isDown in [true, false] {
        let event = CGEvent(keyboardEventSource: hand, virtualKey: key, keyDown: isDown)
        event?.flags = flags
        event?.post(tap: .cghidEventTap)
    }
}

/// How the programs that come with a Mac go from one page to another.
@MainActor func programs() async {
    let screen = NSScreen.screens[0].frame
    func open(_ words: [String]) async {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/open")
        process.arguments = words
        try? process.run()
        await pause(8)
        // The first time they have something to say.
        for _ in 0..<2 {
            press(36)
            await pause(1.5)
        }
    }
    func page(_ name: String, _ key: CGKeyCode, _ flags: CGEventFlags = command) async {
        await step(name, at: screen, for: 1.4, wide: 320, most: 16) { press(key, flags) }
        await pause(0.6)
    }
    await open(["-a", "Calendar"])
    await page("Calendar: week", 19)
    await page("Calendar: the next week", 124)
    await page("Calendar: day", 18)
    await page("Calendar: the next day", 124)
    await page("Calendar: month", 20)
    await page("Calendar: the next month", 124)
    await page("Calendar: year", 21)
    await page("Calendar: the next year", 124)
    await open(["-a", "Finder", "/Applications/Utilities"])
    await page("Finder: list", 19)
    await page("Finder: icons", 18)
    await page("Finder: up one folder", 126)
    await page("Finder: back", 33)
    await open(["-a", "System Settings"])
    await page("System Settings: the next page", 125, [])
    await page("System Settings: one more", 125, [])
}

@MainActor final class Looker: NSObject, @preconcurrency QLPreviewPanelDataSource, @preconcurrency QLPreviewPanelDelegate {
    var file = URL(fileURLWithPath: "/")
    var from = NSRect.zero
    func numberOfPreviewItems(in _: QLPreviewPanel!) -> Int { 1 }
    func previewPanel(_: QLPreviewPanel!, previewItemAt _: Int) -> (any QLPreviewItem)! { file as NSURL }
    func previewPanel(_: QLPreviewPanel!, sourceFrameOnScreenFor _: (any QLPreviewItem)!) -> NSRect { from }
}

@MainActor let looker = MainActor.assumeIsolated { Looker() }

@MainActor func lists() async {
    let split = NSSplitViewController()
    func item(_ make: (NSViewController) -> NSSplitViewItem, _ inside: NSView) -> NSSplitViewItem {
        let controller = NSViewController()
        controller.view = inside
        return make(controller)
    }
    func scrolling(_ table: NSTableView) -> NSScrollView {
        let column = NSTableColumn(identifier: .init("one"))
        column.width = 200
        table.addTableColumn(column)
        table.headerView = nil
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 240, height: 440))
        scroll.documentView = table
        scroll.hasVerticalScroller = true
        return scroll
    }
    let (rows, tree) = (Rows(), Tree())
    let outline = NSOutlineView()
    (outline.dataSource, outline.delegate) = (tree, tree)
    outline.style = .sourceList
    let side = item(NSSplitViewItem.init(sidebarWithViewController:), scrolling(outline))
    outline.outlineTableColumn = outline.tableColumns[0]
    let table = NSTableView()
    (table.dataSource, table.delegate) = (rows, rows)
    split.addSplitViewItem(side)
    split.addSplitViewItem(item(NSSplitViewItem.init(viewController:), scrolling(table)))
    let inspector = item(NSSplitViewItem.init(inspectorWithViewController:), NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 440)))
    inspector.isCollapsed = true
    split.addSplitViewItem(inspector)
    let window = makeWindow("Lists", NSSize(width: 860, height: 460), [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView])
    window.contentViewController = split
    window.setContentSize(NSSize(width: 860, height: 460))
    window.center()
    window.makeKeyAndOrderFront(nil)
    outline.reloadData()
    table.reloadData()
    await pause(1)
    let area = window.frame
    await step("group in the sidebar opens", at: area, wide: 300) { outline.animator().expandItem(tree.groups[0]) }
    await step("group in the sidebar closes", at: area, wide: 300) { outline.animator().collapseItem(tree.groups[0]) }
    await step("row in the sidebar is chosen", at: area, wide: 300) { outline.selectRowIndexes([1], byExtendingSelection: false) }
    await step("row comes, as usual", at: area, wide: 300) {
        rows.names.insert("New", at: 2)
        table.insertRows(at: [2], withAnimation: .effectGap)
    }
    await step("row comes, fading", at: area, wide: 300) {
        rows.names.insert("Newer", at: 2)
        table.insertRows(at: [2], withAnimation: [.slideDown, .effectFade])
    }
    await step("row goes", at: area, wide: 300) {
        rows.names.remove(at: 2)
        table.removeRows(at: [2], withAnimation: [.slideUp, .effectFade])
    }
    await step("row moves", at: area, wide: 300) {
        rows.names.insert(rows.names.remove(at: 2), at: 6)
        table.moveRow(at: 2, to: 6)
    }
    await step("sidebar goes", at: area, wide: 300) { split.toggleSidebar(nil) }
    await step("sidebar comes", at: area, wide: 300) { split.toggleSidebar(nil) }
    await step("inspector comes", at: area, wide: 300) { inspector.animator().isCollapsed = false }
    await step("inspector goes", at: area, wide: 300) { inspector.animator().isCollapsed = true }
    await step("list scrolls to its end by itself", at: area, wide: 300) { table.scrollToEndOfDocument(nil) }
    await step("scroll bars go", at: area, for: 2.5, wide: 300) { table.enclosingScrollView!.flashScrollers() }
    window.close()
}

@MainActor final class Shown: ObservableObject {
    @Published var sheet = false
    @Published var popover = false
    @Published var alert = false
    @Published var group = false
    @Published var part = false
    @Published var path: [String] = []
    @Published var names = ["One", "Two", "Three"]
    @Published var tab = 0
}

struct Gallery: View {
    @ObservedObject var shown: Shown
    var body: some View {
        NavigationStack(path: $shown.path) {
            VStack(spacing: 14) {
                Button("Popover") {}.popover(isPresented: $shown.popover) { Text("A popover").padding(40) }
                DisclosureGroup("Group", isExpanded: $shown.group) { Text("Inside").frame(height: 80) }.frame(width: 240)
                if shown.part { Text("A part that comes").frame(width: 240, height: 40).background(.blue.opacity(0.3)) }
                List { ForEach(shown.names, id: \.self) { Text($0) } }.frame(width: 240, height: 140)
                TabView(selection: $shown.tab) {
                    Text("First").tabItem { Text("First") }.tag(0)
                    Text("Second").tabItem { Text("Second") }.tag(1)
                }.frame(width: 300, height: 90)
            }
            .frame(width: 600, height: 480)
            .navigationDestination(for: String.self) { Text($0).font(.largeTitle).frame(maxWidth: .infinity, maxHeight: .infinity) }
        }
        .sheet(isPresented: $shown.sheet) { Text("A sheet").padding(80) }
        .alert("An alert", isPresented: $shown.alert) { Button("OK") {} }
    }
}

@MainActor func swiftUI() async {
    for (name, spring) in [("usual", Spring()), ("smooth", .smooth), ("snappy", .snappy), ("bouncy", .bouncy)] {
        say("spring \(name): duration \(short(spring.duration)) bounce \(short(spring.bounce)) stiffness \(short(spring.stiffness)) damping \(short(spring.damping)) mass \(short(spring.mass)) settles in \(short(spring.settlingDuration))")
    }
    say("the usual animation: \(Animation.default)")
    say("interactive: \(Animation.interactiveSpring), \(Animation.interactiveSpring())")
    say("ease in and out: \(Animation.easeInOut)")
    let shown = Shown()
    let window = makeWindow("SwiftUI", NSSize(width: 600, height: 480))
    window.contentView = NSHostingView(rootView: Gallery(shown: shown))
    window.makeKeyAndOrderFront(nil)
    await pause(1)
    let area = window.frame.insetBy(dx: -20, dy: -20)
    await step("SwiftUI popover opens", at: area) { shown.popover = true }
    await step("SwiftUI popover closes", at: area) { shown.popover = false }
    await step("SwiftUI sheet opens", at: area) { shown.sheet = true }
    await step("SwiftUI sheet closes", at: area) { shown.sheet = false }
    await step("SwiftUI alert opens", at: area) { shown.alert = true }
    await step("SwiftUI alert closes", at: area) { shown.alert = false }
    await step("SwiftUI group opens", at: area) { withAnimation { shown.group = true } }
    await step("SwiftUI group closes", at: area) { withAnimation { shown.group = false } }
    await step("SwiftUI part comes", at: area) { withAnimation { shown.part = true } }
    await step("SwiftUI part goes", at: area) { withAnimation { shown.part = false } }
    await step("SwiftUI row comes", at: area) { withAnimation { shown.names.insert("New", at: 1) } }
    await step("SwiftUI row goes", at: area) { withAnimation { _ = shown.names.remove(at: 1) } }
    await step("SwiftUI tab changes", at: area) { shown.tab = 1 }
    await step("SwiftUI page is pushed", at: area) { shown.path = ["Inside"] }
    await step("SwiftUI page is popped", at: area) { shown.path = [] }
    window.close()
}

@MainActor func everything() async {
    let system = ProcessInfo.processInfo.operatingSystemVersionString
    let screen = NSScreen.screens[0]
    say("macOS \(system), screen \(screen.frame.size) at \(screen.backingScaleFactor)x, \(screen.maximumFramesPerSecond) pictures per second")
    say("may look at the screen: \(CGPreflightScreenCaptureAccess()), may use the mouse: \(CGPreflightPostEventAccess())")
    say("reduce motion: \(NSWorkspace.shared.accessibilityDisplayShouldReduceMotion), reduce transparency: \(NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency), usual duration: \(NSAnimationContext.current.duration)")
    await windows()
    await dialogs()
    await flyouts()
    await menus()
    await controls()
    await lists()
    await swiftUI()
    await bars()
    await shell()
    await programs()
    say("\ndone")
    exit(0)
}

letItMove()
Given.listen()
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let bar = NSMenu()
let item = NSMenuItem()
item.submenu = NSMenu(title: "App")
bar.addItem(item)
app.mainMenu = bar
app.finishLaunching()
app.activate(ignoringOtherApps: true)
RunLoop.main.perform { Task { @MainActor in
    await pause(1)
    await everything()
} }
app.run()
