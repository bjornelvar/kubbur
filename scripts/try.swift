// Finds a window of a process, and presses keys and the mouse as a person would.
import CoreGraphics
import Foundation
let args = CommandLine.arguments
let source = CGEventSource(stateID: .hidSystemState)
func windows(_ pid: Int) -> [[String: Any]] {
    (CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]).filter {
        $0["kCGWindowOwnerPID"] as? Int == pid && $0["kCGWindowLayer"] as? Int == 0
    }
}
switch args[1] {
case "windows":
    for w in windows(Int(args[2])!) {
        let b = w["kCGWindowBounds"] as! [String: Any]
        print(w["kCGWindowNumber"]!, w["kCGWindowIsOnscreen"] ?? 0, b["X"]!, b["Y"]!, b["Width"]!, b["Height"]!, w["kCGWindowName"] ?? "")
    }
case "type":
    for c in args[2].utf16 {
        for down in [true, false] {
            let e = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)!
            e.flags = []
            e.keyboardSetUnicodeString(stringLength: 1, unicodeString: [c])
            e.post(tap: .cghidEventTap)
            usleep(4000)
        }
    }
case "key":
    // A key code, then cmd shift alt ctrl.
    var flags: CGEventFlags = []
    let mods: [(String, CGEventFlags, CGKeyCode)] = [("cmd", .maskCommand, 55), ("shift", .maskShift, 56), ("alt", .maskAlternate, 58), ("ctrl", .maskControl, 59)]
    let held = mods.filter { args[3...].contains($0.0) }
    for m in held {
        flags.insert(m.1)
        let e = CGEvent(keyboardEventSource: source, virtualKey: m.2, keyDown: true)!
        e.flags = flags
        e.post(tap: .cghidEventTap)
        usleep(20000)
    }
    for down in [true, false] {
        let e = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(args[2])!, keyDown: down)!
        e.flags = flags
        e.post(tap: .cghidEventTap)
        usleep(20000)
    }
    for m in held.reversed() {
        flags.remove(m.1)
        let e = CGEvent(keyboardEventSource: source, virtualKey: m.2, keyDown: false)!
        e.flags = flags
        e.post(tap: .cghidEventTap)
        usleep(20000)
    }
case "click", "drag", "move":
    let from = CGPoint(x: Double(args[2])!, y: Double(args[3])!)
    func post(_ type: CGEventType, _ at: CGPoint) {
        CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: at, mouseButton: .left)!.post(tap: .cghidEventTap)
        usleep(30000)
    }
    post(.mouseMoved, from)
    if args[1] == "move" { break }
    post(.leftMouseDown, from)
    if args[1] == "drag" {
        let to = CGPoint(x: Double(args[4])!, y: Double(args[5])!)
        for i in 1...10 { post(.leftMouseDragged, CGPoint(x: from.x + (to.x - from.x) * Double(i) / 10, y: from.y + (to.y - from.y) * Double(i) / 10)) }
        post(.leftMouseUp, to)
    } else {
        post(.leftMouseUp, from)
    }
case "scroll":
    for _ in 0..<Int(args[3])! {
        CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 1, wheel1: Int32(args[2])!, wheel2: 0, wheel3: 0)!.post(tap: .cghidEventTap)
        usleep(20000)
    }
default: exit(2)
}
