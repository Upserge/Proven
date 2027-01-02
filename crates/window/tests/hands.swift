// Finds what a screen reader finds in Proven on a Mac, and presses keys. Used by use.sh.
//   find NAME | press NAME | type TEXT | key CODE [command|control|shift|option ...] | all
// NAME may have * in it. Each waits for up to 30 seconds and fails if it is not there by then.
import AppKit
import ApplicationServices

let words = Array(CommandLine.arguments.dropFirst())

func fail(_ why: String) -> Never {
    FileHandle.standardError.write((why + "\n").data(using: .utf8)!)
    exit(1)
}

func app() -> AXUIElement? {
    NSRunningApplication.runningApplications(withBundleIdentifier: "io.github.upserge.proven").first
        .map { AXUIElementCreateApplication($0.processIdentifier) }
}

func get(_ e: AXUIElement, _ what: String) -> AnyObject? {
    var v: AnyObject?
    return AXUIElementCopyAttributeValue(e, what as CFString, &v) == .success ? v : nil
}

func names(_ e: AXUIElement) -> [String] {
    [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute].compactMap { get(e, $0) as? String }.filter { !$0.isEmpty }
}

func everything(_ e: AXUIElement, _ visit: (AXUIElement) -> Bool) -> Bool {
    if visit(e) { return true }
    for child in get(e, kAXChildrenAttribute) as? [AXUIElement] ?? [] where everything(child, visit) { return true }
    return false
}

func find(_ name: String) -> AXUIElement {
    let parts = name.components(separatedBy: "*")
    func fits(_ text: String) -> Bool {
        guard text.hasPrefix(parts[0]), text.hasSuffix(parts.last!) else { return false }
        var rest = Substring(text)
        for p in parts where !p.isEmpty {
            guard let at = rest.range(of: p) else { return false }
            rest = rest[at.upperBound...]
        }
        return parts.count > 1 || text == name
    }
    let end = Date().addingTimeInterval(30)
    while Date() < end {
        var found: AXUIElement?
        for w in app().flatMap({ get($0, kAXWindowsAttribute) as? [AXUIElement] }) ?? [] {
            if everything(w, { e in
                if names(e).contains(where: fits) { found = e }
                return found != nil
            }) { return found! }
        }
        usleep(200_000)
    }
    fail("'\(name)' is not there")
}

func post(_ code: CGKeyCode, _ flags: CGEventFlags, _ text: String? = nil, down: Bool) {
    let e = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)!
    e.flags = flags
    if let text { e.keyboardSetUnicodeString(stringLength: text.utf16.count, unicodeString: Array(text.utf16)) }
    e.post(tap: .cghidEventTap)
    usleep(15_000)
}

func post(_ code: CGKeyCode, _ flags: CGEventFlags, _ text: String? = nil) {
    post(code, flags, text, down: true)
    post(code, flags, text, down: false)
}

if !AXIsProcessTrusted() { fail("This may not look at other apps") }
switch words.first {
case "find": print(names(find(words[1])).joined(separator: " | "))
case "press":
    // Proven takes no press on something that has only just appeared.
    _ = find(words[1])
    sleep(1)
    let e = find(words[1])
    // A field is not pressed but typed in.
    let field = [kAXTextFieldRole, kAXTextAreaRole].contains(get(e, kAXRoleAttribute) as? String ?? "")
    let done = field
        ? AXUIElementSetAttributeValue(e, kAXFocusedAttribute as CFString, kCFBooleanTrue)
        : AXUIElementPerformAction(e, kAXPressAction as CFString)
    if done != .success { fail("'\(words[1])' could not be pressed: \(done.rawValue)") }
case "type": words[1].forEach { post(0, [], String($0)) }
case "key":
    // Pressed and let go like the others, because the app goes by that.
    let keys: [String: (CGKeyCode, CGEventFlags)] = [
        "command": (55, .maskCommand), "shift": (56, .maskShift), "option": (58, .maskAlternate), "control": (59, .maskControl),
    ]
    let held = words.dropFirst(2).map { keys[$0]! }
    var flags: CGEventFlags = []
    for (code, flag) in held { flags.formUnion(flag); post(code, flags, down: true) }
    post(CGKeyCode(words[1])!, flags)
    for (code, flag) in held.reversed() { flags.subtract(flag); post(code, flags, down: false) }
case "all":
    for w in app().flatMap({ get($0, kAXWindowsAttribute) as? [AXUIElement] }) ?? [] {
        _ = everything(w) { e in print(get(e, kAXRoleAttribute) as? String ?? "?", names(e)); return false }
    }
default: fail("What?")
}
usleep(200_000)
