// Takes pictures of what macOS has for forms, questions, lists and controls, and of Apple's own apps, to compare the app
// with. The first argument is the folder for the pictures.

import AppKit
import SwiftUI

let folder = URL(fileURLWithPath: CommandLine.arguments.dropFirst().first ?? "looks")
/// Only what has one of these in its name, if there are any.
let wanted = CommandLine.arguments.dropFirst(2).map { $0.lowercased() }
let hand = CGEventSource(stateID: .hidSystemState)

func say(_ text: String) {
    print(text)
    fflush(stdout)
}

func isWanted(_ name: String) -> Bool { wanted.isEmpty || wanted.contains { name.lowercased().contains($0) } }

@MainActor func pause(_ seconds: Double) async { try? await Task.sleep(for: .seconds(seconds)) }

/// Runs a program and waits for it, but not for longer than a while.
@discardableResult
@MainActor func run(_ program: String, _ words: [String], longest: Double = 12) async -> String {
    let (process, pipe) = (Process(), Pipe())
    process.executableURL = URL(fileURLWithPath: program)
    process.arguments = words
    process.standardOutput = pipe
    process.standardError = pipe
    guard (try? process.run()) != nil else { return "cannot run \(program)" }
    let end = Date().addingTimeInterval(longest)
    while process.isRunning && Date() < end { await pause(0.05) }
    if process.isRunning {
        process.terminate()
        return "took too long"
    }
    return String(data: pipe.fileHandleForReading.availableData, encoding: .utf8) ?? ""
}

/// A picture of a part of the screen, or of all of it.
@MainActor func picture(_ name: String, _ area: NSRect? = nil) async {
    var words = ["-x", "-t", "png"]
    if let area {
        let high = NSScreen.screens[0].frame.height
        let shown = area.intersection(NSScreen.screens[0].frame)
        words.append("-R\(Int(shown.minX)),\(Int(high - shown.maxY)),\(Int(shown.width)),\(Int(shown.height))")
    }
    let file = folder.appendingPathComponent("\(name).png").path
    let answer = await run("/usr/sbin/screencapture", words + [file])
    say("\(name) \(area.map { "\($0.size)" } ?? "") \(answer)")
}

@MainActor func mouse(_ type: CGEventType, _ at: CGPoint, _ button: CGMouseButton = .left) {
    let event = CGEvent(mouseEventSource: hand, mouseType: type, mouseCursorPosition: at, mouseButton: button)
    event?.setIntegerValueField(.mouseEventClickState, value: 1)
    event?.post(tap: .cghidEventTap)
}

@MainActor func press(_ at: CGPoint) async {
    mouse(.mouseMoved, at)
    await pause(0.15)
    mouse(.leftMouseDown, at)
    await pause(0.05)
    mouse(.leftMouseUp, at)
}

@MainActor func key(_ code: CGKeyCode, _ with: CGEventFlags = []) async {
    for down in [true, false] {
        let event = CGEvent(keyboardEventSource: hand, virtualKey: code, keyDown: down)
        event?.flags = with
        event?.post(tap: .cghidEventTap)
        await pause(0.03)
    }
}

@MainActor func type(_ words: String) async {
    for letter in words.utf16 {
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: hand, virtualKey: 0, keyDown: down)
            event?.keyboardSetUnicodeString(stringLength: 1, unicodeString: [letter])
            event?.flags = []
            event?.post(tap: .cghidEventTap)
        }
        await pause(0.02)
    }
}

/// Where a place of a window is on the screen. Both count from the top left.
@MainActor func on(_ window: NSWindow, _ x: Double, _ y: Double) -> CGPoint {
    CGPoint(x: window.frame.minX + x, y: NSScreen.screens[0].frame.height - window.frame.maxY + y)
}

/// The largest the screen can be, best with two pixels for each point.
@MainActor func enlarge() async {
    let display = CGMainDisplayID()
    let all = CGDisplayCopyAllDisplayModes(display, [kCGDisplayShowDuplicateLowResolutionModes: true] as CFDictionary) as? [CGDisplayMode] ?? []
    for mode in all { say("mode \(mode.width)x\(mode.height) of \(mode.pixelWidth)x\(mode.pixelHeight)") }
    let sharp = all.filter { $0.pixelWidth == 2 * $0.width && $0.width >= 1280 }
    let best = (sharp.isEmpty ? all.filter { $0.width <= 1920 } : sharp).max { $0.width < $1.width }
    if let best { say("takes \(best.width)x\(best.height) of \(best.pixelWidth): \(CGDisplaySetDisplayMode(display, best, nil).rawValue)") }
    await pause(3)
}

// What the app has too, made with SwiftUI.

@MainActor @Observable final class State {
    var title = "Swimming lessons"
    var place = ""
    var notes = "Bring goggles and a towel. The door at the back is open from half past three."
    var allDay = false
    var isOn = true
    var begins = Date(timeIntervalSince1970: 1_800_000_000)
    var ends = Date(timeIntervalSince1970: 1_800_003_600)
    var again = "Every Week"
    var calendar = "Family"
    var count = 2
    var level = 0.4
    var color = Color.blue
    var search = ""
    var picked: String? = "Family"
    var row: String? = "Row 2"
    var kind = "Day"
    var secret = "password"
    var isAsking = false
    var isChoosing = false
    var hasSheet = false
    var hasPopover = false
    var isOpen = true
    var inspects = false
}

struct EventForm: View {
    @Bindable var state: State
    var body: some View {
        Form {
            Section {
                TextField("Title", text: $state.title)
                TextField("Location", text: $state.place, prompt: Text("Add a place"))
            }
            Section {
                Toggle("All-day", isOn: $state.allDay)
                DatePicker("Starts", selection: $state.begins)
                DatePicker("Ends", selection: $state.ends)
                Picker("Repeat", selection: $state.again) {
                    ForEach(["Never", "Every Day", "Every Week", "Every 2 Weeks", "Every Month", "Every Year"], id: \.self) { Text($0) }
                }
            }
            Section("People") {
                LabeledContent("Anna", value: "Invited")
                LabeledContent("Ben") { Text("Coming") }
                Button("Add Someone") {}
            }
            Section {
                TextField("Notes", text: $state.notes, axis: .vertical).lineLimit(3...6)
            } header: {
                Text("Notes")
            } footer: {
                Text("Everybody in this calendar can read them.")
            }
        }
        .formStyle(.grouped)
    }
}

struct Settings: View {
    @Bindable var state: State
    var body: some View {
        Form {
            Section("Notifications") {
                Toggle(isOn: $state.isOn) {
                    Text("Allow notifications")
                    Text("Show them on this Mac also when the app is closed.")
                }
                Picker("Show previews", selection: $state.calendar) { ForEach(["Always", "Family", "Never"], id: \.self) { Text($0) } }
                Picker("Style", selection: $state.kind) { ForEach(["Day", "Week", "Month"], id: \.self) { Text($0) } }.pickerStyle(.segmented)
                Picker("Order", selection: $state.kind) { ForEach(["Day", "Week", "Month"], id: \.self) { Text($0) } }.pickerStyle(.radioGroup)
            }
            Section {
                Slider(value: $state.level) { Text("Volume") }
                Stepper("Copies: \(state.count)", value: $state.count)
                ColorPicker("Color", selection: $state.color)
                SecureField("Password", text: $state.secret)
                LabeledContent("Version", value: "27.0.1")
                LabeledContent("Storage") { ProgressView(value: 0.6).frame(width: 160) }
            }
            Section {
                DisclosureGroup("Advanced", isExpanded: $state.isOpen) {
                    Toggle("Keep old versions", isOn: $state.allDay)
                    TextField("Address", text: $state.place, prompt: Text("home.example.com"))
                }
                HStack {
                    Button("Reset…") {}
                    Button("Delete Account…", role: .destructive) {}
                    Spacer()
                    HelpLink {}
                }
            }
        }
        .formStyle(.grouped)
    }
}

struct Controls: View {
    @Bindable var state: State
    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            ForEach([ControlSize.small, .regular, .large, .extraLarge], id: \.self) { size in
                HStack(spacing: 12) {
                    Button("Bordered") {}.buttonStyle(.bordered)
                    Button("Save") {}.buttonStyle(.borderedProminent)
                    Button("Delete", role: .destructive) {}.buttonStyle(.bordered)
                    Button("Not Now") {}.buttonStyle(.bordered).disabled(true)
                    Button("Glass") {}.buttonStyle(.glass)
                    Button("Prominent") {}.buttonStyle(.glassProminent)
                    Button("Borderless") {}.buttonStyle(.borderless)
                    Button("Link") {}.buttonStyle(.link)
                    Menu("Menu") { Button("One") {} }.fixedSize()
                }.controlSize(size)
            }
            HStack(spacing: 16) {
                Toggle("Switch", isOn: $state.isOn).toggleStyle(.switch)
                Toggle("Off", isOn: $state.allDay).toggleStyle(.switch)
                Toggle("Checkbox", isOn: $state.isOn).toggleStyle(.checkbox)
                Toggle("Button", isOn: $state.isOn).toggleStyle(.button)
                Picker("", selection: $state.kind) { ForEach(["Day", "Week", "Month"], id: \.self) { Text($0) } }.pickerStyle(.segmented).frame(width: 220)
                Picker("", selection: $state.again) { ForEach(["Every Day", "Every Week"], id: \.self) { Text($0) } }.frame(width: 140)
            }
            HStack(spacing: 16) {
                TextField("", text: $state.title).textFieldStyle(.roundedBorder).frame(width: 180)
                TextField("", text: $state.place, prompt: Text("Placeholder")).textFieldStyle(.roundedBorder).frame(width: 180)
                Slider(value: $state.level).frame(width: 160)
                Slider(value: $state.level, in: 0...1, step: 0.2).frame(width: 160)
            }
            HStack(spacing: 24) {
                ProgressView()
                ProgressView().controlSize(.small)
                ProgressView(value: 0.6).frame(width: 160)
                ProgressView(value: 0.6).progressViewStyle(.circular)
                Gauge(value: 0.6) { Text("Storage") } currentValueLabel: { Text("60%") }.frame(width: 180)
                Text("3").badgeLike()
            }
            GroupBox("Group") { Text("What is in a group").padding(8) }
        }.padding(24)
    }
}

extension View {
    func badgeLike() -> some View { padding(.horizontal, 6).background(.red, in: .capsule).foregroundStyle(.white) }
}

struct Browser: View {
    @Bindable var state: State
    let isEmpty: Bool
    var body: some View {
        NavigationSplitView {
            List(selection: $state.picked) {
                Section("Home") {
                    Label("Family", systemImage: "house").badge(3).tag("Family")
                    Label("Work", systemImage: "briefcase").tag("Work")
                    Label("Holidays", systemImage: "globe").tag("Holidays")
                }
                Section("Shared") { Label("Friends", systemImage: "person.2").tag("Friends") }
            }
        } content: {
            List(selection: $state.row) {
                ForEach(1..<12) { number in
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Row \(number)").font(.headline)
                        Text("What it is about, in a few words").font(.subheadline).foregroundStyle(.secondary)
                    }.tag("Row \(number)")
                }
            }.navigationTitle("Family").navigationSubtitle("11 notes")
        } detail: {
            Group {
                if isEmpty {
                    ContentUnavailableView("No Notes", systemImage: "note.text", description: Text("Notes that you write appear here."))
                } else {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 12) {
                            Text("Large Title").font(.largeTitle)
                            Text("Title").font(.title)
                            Text("Title 2").font(.title2)
                            Text("Title 3").font(.title3)
                            Text("Headline").font(.headline)
                            Text("Body. The quick brown fox jumps over the lazy dog, and then once more.").font(.body)
                            Text("Callout").font(.callout)
                            Text("Subheadline").font(.subheadline)
                            Text("Footnote").font(.footnote)
                            Text("Caption").font(.caption)
                        }.padding(20).frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
            .toolbar {
                ToolbarItemGroup(placement: .navigation) { Button("Back", systemImage: "chevron.left") {}; Button("Forward", systemImage: "chevron.right") {} }
                ToolbarItemGroup { Button("Share", systemImage: "square.and.arrow.up") {}; Button("Delete", systemImage: "trash") {} }
                ToolbarSpacer(.fixed)
                ToolbarItem { Button("New", systemImage: "square.and.pencil") {} }
                ToolbarItem { Button("Done") {}.buttonStyle(.glassProminent) }
            }
            .searchable(text: $state.search)
            .inspector(isPresented: $state.inspects) { Settings(state: state) }
        }
    }
}

struct People: View {
    @Bindable var state: State
    struct Person: Identifiable { let id: Int; let name: String; let role: String; let since: String }
    let people = (1...9).map { Person(id: $0, name: ["Anna", "Ben", "Clara"][$0 % 3] + " \($0)", role: "Family", since: "202\($0)") }
    @SwiftUI.State var chosen: Set<Int> = [2, 3]
    var body: some View {
        Table(people, selection: $chosen) {
            TableColumn("Name", value: \.name)
            TableColumn("Role", value: \.role)
            TableColumn("Since", value: \.since)
        }
    }
}

struct Asking: View {
    @Bindable var state: State
    var body: some View {
        EventForm(state: state)
            .popover(isPresented: $state.hasPopover, arrowEdge: .trailing) { EventForm(state: state).frame(width: 340, height: 420) }
            .sheet(isPresented: $state.hasSheet) {
                NavigationStack {
                    EventForm(state: state)
                        .navigationTitle("New Event")
                        .toolbar {
                            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { state.hasSheet = false } }
                            ToolbarItem(placement: .destructiveAction) { Button("Delete Event", role: .destructive) {} }
                            ToolbarItem(placement: .confirmationAction) { Button("Add") {} }
                        }
                }.frame(width: 460, height: 520)
            }
            .alert("Delete “Swimming lessons”?", isPresented: $state.isAsking) {
                Button("Delete", role: .destructive) {}
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("It is taken out of the calendar for everybody. You can’t undo this.")
            }
            .confirmationDialog("Delete “Swimming lessons”?", isPresented: $state.isChoosing) {
                Button("Delete Only This Event", role: .destructive) {}
                Button("Delete All Future Events", role: .destructive) {}
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("This event repeats.")
            }
    }
}

@MainActor func show<V: View>(_ title: String, _ size: NSSize, _ view: V) async -> NSWindow {
    let window = NSWindow(contentRect: NSRect(origin: .zero, size: size),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.title = title
    window.isReleasedWhenClosed = false
    window.contentViewController = NSHostingController(rootView: view)
    window.setContentSize(size)
    window.center()
    window.makeKeyAndOrderFront(nil)
    NSApp.activate(ignoringOtherApps: true)
    await pause(1)
    return window
}

@MainActor func close(_ window: NSWindow) async {
    window.close()
    await pause(0.4)
}

@MainActor func around(_ window: NSWindow) -> NSRect { window.frame.insetBy(dx: -40, dy: -40) }

@MainActor func own(_ mode: String) async {
    if isWanted("form") {
        let state = State()
        let window = await show("New Event", NSSize(width: 520, height: 640), EventForm(state: state))
        await picture("\(mode)-form", around(window))
        // The menus of all choices there, and of a date.
        for y in stride(from: 200.0, through: 330, by: 32) {
            await press(on(window, 440, y))
            await pause(0.6)
            await picture("\(mode)-form-pressed-\(Int(y))", around(window))
            await key(53)
            await pause(0.5)
        }
        await close(window)
        let settings = await show("Settings", NSSize(width: 560, height: 700), Settings(state: State()))
        await picture("\(mode)-settings-form", around(settings))
        await close(settings)
    }
    if isWanted("controls") {
        let window = await show("Controls", NSSize(width: 900, height: 480), Controls(state: State()))
        await picture("\(mode)-controls", around(window))
        await close(window)
    }
    if isWanted("browser") {
        for isEmpty in [false, true] {
            let state = State()
            let window = await show("Browser", NSSize(width: 1000, height: 560), Browser(state: state, isEmpty: isEmpty))
            await picture("\(mode)-browser\(isEmpty ? "-empty" : "")", around(window))
            if isEmpty {
                state.inspects = true
                await pause(0.8)
                await picture("\(mode)-browser-inspector", around(window))
            }
            await close(window)
        }
        let table = await show("Table", NSSize(width: 640, height: 360), People(state: State()))
        await picture("\(mode)-table", around(table))
        await close(table)
    }
    if isWanted("asking") {
        let state = State()
        let window = await show("Asking", NSSize(width: 560, height: 640), Asking(state: state))
        for (name, what) in [("sheet", \State.hasSheet), ("alert", \.isAsking), ("choosing", \.isChoosing), ("popover", \.hasPopover)] {
            state[keyPath: what] = true
            await pause(0.9)
            await picture("\(mode)-asking-\(name)", around(window).insetBy(dx: -200, dy: -40))
            state[keyPath: what] = false
            await pause(0.7)
        }
        // The questions of AppKit, with everything that they can have.
        let alert = NSAlert()
        alert.messageText = "Do you want to keep this document?"
        alert.informativeText = "You can choose to keep your changes, or delete it right away. You can’t undo this."
        for title in ["Keep", "Delete", "Cancel"] { alert.addButton(withTitle: title) }
        alert.buttons[1].hasDestructiveAction = true
        alert.showsSuppressionButton = true
        alert.beginSheetModal(for: window, completionHandler: { _ in })
        await pause(0.8)
        await picture("\(mode)-asking-three", around(window))
        window.endSheet(alert.window)
        await pause(0.6)
        let naming = NSAlert()
        naming.messageText = "New folder"
        naming.informativeText = "Name of the folder in “Photos”:"
        let field = NSTextField(string: "untitled folder")
        field.frame = NSRect(x: 0, y: 0, width: 230, height: 24)
        naming.accessoryView = field
        naming.addButton(withTitle: "Create")
        naming.addButton(withTitle: "Cancel")
        naming.beginSheetModal(for: window, completionHandler: { _ in })
        await pause(0.8)
        await picture("\(mode)-asking-name", around(window))
        window.endSheet(naming.window)
        await close(window)
    }
}

/// An app of Apple, with what is pressed after it is open: each picture has its keys.
struct AppleApp {
    let name: String
    var keys: [(String, CGKeyCode, CGEventFlags)] = []
}

@MainActor func theirs(_ mode: String) async {
    let new: (String, CGKeyCode, CGEventFlags) = ("new", 45, .maskCommand)
    let settings: (String, CGKeyCode, CGEventFlags) = ("settings", 43, .maskCommand)
    let apps = [
        AppleApp(name: "Calendar", keys: [("week", 19, .maskCommand), ("month", 20, .maskCommand), new, settings]),
        AppleApp(name: "Reminders", keys: [new, settings]), AppleApp(name: "Contacts", keys: [new]),
        AppleApp(name: "Notes", keys: [new]), AppleApp(name: "Photos"), AppleApp(name: "Finder", keys: [new]),
        AppleApp(name: "Weather"), AppleApp(name: "Maps"), AppleApp(name: "Home"), AppleApp(name: "Messages", keys: [new]),
        AppleApp(name: "Mail"), AppleApp(name: "Music"), AppleApp(name: "Passwords"), AppleApp(name: "Freeform"),
        AppleApp(name: "Clock"), AppleApp(name: "Stocks"), AppleApp(name: "News"), AppleApp(name: "Journal"),
        AppleApp(name: "Dictionary"), AppleApp(name: "App Store"),
    ]
    for app in apps where isWanted(app.name) {
        let answer = await run("/usr/bin/open", ["-a", app.name])
        if !answer.isEmpty { say("\(app.name): \(answer)") }
        await pause(5)
        await picture("\(mode)-app-\(app.name)")
        // Most of them say what is new first.
        await key(36)
        await pause(2)
        await picture("\(mode)-app-\(app.name)-then")
        for (name, code, with) in app.keys {
            await key(code, with)
            await pause(1.5)
            await picture("\(mode)-app-\(app.name)-\(name)")
        }
        await run("/usr/bin/killall", [app.name])
        await pause(0.5)
    }
    if isWanted("system settings") {
        for pane in ["Appearance-Settings", "Users-Groups-Settings", "Notifications-Settings", "Internet-Accounts-Settings", "Sound-Settings",
                     "Passwords-Settings", "Family-Settings", "General-Settings", "Network-Settings", "Lock-Screen-Settings"] {
            await run("/usr/bin/open", ["x-apple.systempreferences:com.apple.\(pane).extension"])
            await pause(3)
            await picture("\(mode)-app-System Settings-\(pane.dropLast(9))")
        }
        await run("/usr/bin/killall", ["System Settings"])
    }
}

@MainActor func everything() async {
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    await enlarge()
    let screen = NSScreen.screens[0]
    say("macOS \(ProcessInfo.processInfo.operatingSystemVersionString), screen \(screen.frame.size) at \(screen.backingScaleFactor)x")
    for mode in ["day", "night"] {
        await run("/usr/bin/osascript", ["-e", "tell application \"System Events\" to tell appearance preferences to set dark mode to \(mode == "night")"])
        await pause(1.5)
        await own(mode)
        await theirs(mode)
    }
    say("done")
    exit(0)
}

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
