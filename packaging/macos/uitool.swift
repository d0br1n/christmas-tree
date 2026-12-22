// Helper for test.sh: look at a process's windows and post real mouse and key events.
//
//   uitool windows PID      "layer x y width height" of each on-screen window of the process
//   uitool uncovered PID    "x y" of a point of its widget (the window below the normal level) that no window covers
//   uitool front            the bundle identifier of the frontmost application, "-" without one
//   uitool menu PID         "layer front|behind" of its smallest-level popup: a window under 400 points high; "behind"
//                           when another process's ordinary window is over it
//   uitool policy PID       the activation policy: 0 regular (has a Dock tile), 1 accessory, 2 prohibited
//   uitool right|left X Y   click there (screen points, from the top left)
//   uitool key CODE         press and release a virtual key
//   uitool may-post         "true" when this process is allowed to post events
import AppKit
import CoreGraphics

struct Window {
    let pid: Int
    let layer: Int
    let bounds: CGRect
}

// front to back
func windows() -> [Window] {
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
    return list.compactMap { w -> Window? in
        if (w[kCGWindowAlpha as String] as? Double ?? 1) == 0 { return nil }
        let b = CGRect(dictionaryRepresentation: w[kCGWindowBounds as String] as! CFDictionary)!
        return Window(pid: w[kCGWindowOwnerPID as String] as! Int, layer: w[kCGWindowLayer as String] as! Int, bounds: b)
    }
}

func settle() { usleep(150_000) }

func mouse(_ type: CGEventType, _ at: CGPoint, _ button: CGMouseButton) {
    let e = CGEvent(mouseEventSource: CGEventSource(stateID: .hidSystemState), mouseType: type,
                    mouseCursorPosition: at, mouseButton: button)!
    e.setIntegerValueField(.mouseEventClickState, value: 1)
    e.post(tap: .cghidEventTap)
    settle()
}

let args = CommandLine.arguments
switch args[1] {
case "windows":
    let pid = Int(args[2])!
    for w in windows() where w.pid == pid {
        print(w.layer, Int(w.bounds.minX), Int(w.bounds.minY), Int(w.bounds.width), Int(w.bounds.height))
    }
case "uncovered":
    let pid = Int(args[2])!
    let all = windows()
    guard let i = all.firstIndex(where: { $0.pid == pid && $0.layer < 0 }) else { exit(1) }
    let own = all[i].bounds
    // the menu bar, the Dock and their full-screen overlays are at levels 20 and up
    let above = all[..<i].filter { $0.layer >= all[i].layer && $0.layer < 20 }
    var screen = CGDisplayBounds(CGMainDisplayID())
    screen = screen.insetBy(dx: 10, dy: 40)
    for y in stride(from: own.minY + 40, to: own.maxY - 40, by: 40) {
        for x in stride(from: own.minX + 40, to: own.maxX - 40, by: 40) {
            let p = CGPoint(x: x, y: y)
            if screen.contains(p) && !above.contains(where: { $0.bounds.contains(p) }) {
                print(Int(x), Int(y))
                exit(0)
            }
        }
    }
    exit(1)
case "menu":
    let pid = Int(args[2])!
    let all = windows()
    guard let i = all.firstIndex(where: { $0.pid == pid && $0.bounds.height < 400 }) else { exit(1) }
    let over = all[..<i].contains { $0.pid != pid && $0.layer == 0 && $0.bounds.intersects(all[i].bounds) }
    print(all[i].layer, over ? "behind" : "front")
case "policy":
    guard let app = NSRunningApplication(processIdentifier: pid_t(args[2])!) else { exit(1) }
    print(app.activationPolicy.rawValue)
case "front":
    print(NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "-")
case "right", "left":
    let at = CGPoint(x: Double(args[2])!, y: Double(args[3])!)
    let right = args[1] == "right"
    let button: CGMouseButton = right ? .right : .left
    mouse(.mouseMoved, at, button)
    mouse(right ? .rightMouseDown : .leftMouseDown, at, button)
    mouse(right ? .rightMouseUp : .leftMouseUp, at, button)
case "key":
    for down in [true, false] {
        CGEvent(keyboardEventSource: CGEventSource(stateID: .hidSystemState), virtualKey: CGKeyCode(args[2])!,
                keyDown: down)!.post(tap: .cghidEventTap)
        settle()
    }
case "may-post":
    print(CGPreflightPostEventAccess())
default:
    exit(2)
}
