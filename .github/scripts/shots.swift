// Screenshots of the decorator's panel on macOS, for a look at the font, drawers, sliders and pictures there. FOR CI
// ONLY: it moves the mouse. A shot that cannot be taken is a warning, not a failure.
//
//   swift shots.swift path/to/xmas-tree outdir
import CoreGraphics
import Foundation

setvbuf(stdout, nil, _IONBF, 0)
let bin = CommandLine.arguments[1]
let out = CommandLine.arguments[2]
try FileManager.default.createDirectory(atPath: out, withIntermediateDirectories: true)
let scratch = NSTemporaryDirectory() + "xmas-shots-\(getpid())"
try FileManager.default.createDirectory(atPath: scratch, withIntermediateDirectories: true)

func launch() throws -> Process {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: bin)
    p.environment = ProcessInfo.processInfo.environment.merging(
        ["XDG_CONFIG_HOME": scratch, "XMAS_INSTANCE": "shots"], uniquingKeysWith: { $1 })
    try p.run()
    return p
}
func die(_ why: String) -> Never {
    print("shots: FAIL: \(why)")
    widget.terminate()
    exit(1)
}

let widget = try launch()
sleep(6)
let second = try launch()
sleep(5)
if second.isRunning { die("the second launch did not exit") }

/// The decorator: the widget is 800 wide, the decorator wider (window titles need a permission).
func decorator() -> CGRect? {
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
    for w in list where w[kCGWindowOwnerPID as String] as! Int32 == widget.processIdentifier {
        let b = CGRect(dictionaryRepresentation: w[kCGWindowBounds as String] as! CFDictionary)!
        if b.width > 850 { return b }
    }
    return nil
}
guard let window = decorator() else { die("no decorator window") }
let titleBar = 28.0
let screen = CGDisplayBounds(CGMainDisplayID())
print("screen: \(screen.width)x\(screen.height)  decorator: \(window)")

func post(_ type: CGEventType, _ p: CGPoint) {
    CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: p, mouseButton: .left)?.post(tap: .cghidEventTap)
}
/// Positions on the panel are counted from the window's right edge (the panel is 360 wide) and its content's top.
func at(_ x: Double, _ y: Double) -> CGPoint {
    CGPoint(x: window.maxX - 360 + x, y: window.minY + titleBar + y)
}
func click(_ x: Double, _ y: Double) {
    post(.mouseMoved, at(x, y)); usleep(150_000)
    post(.leftMouseDown, at(x, y)); usleep(80_000)
    post(.leftMouseUp, at(x, y)); usleep(900_000)
}
func shoot(_ name: String) {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    p.arguments = ["-x", "-t", "png", "\(out)/\(name).png"]
    try? p.run()
    p.waitUntilExit()
    let ok = FileManager.default.fileExists(atPath: "\(out)/\(name).png")
    print(ok ? "shot: \(name)" : "::warning::no screenshot \(name)")
}

// the same steps as in shots.ps1
shoot("1-ornaments")
click(145, 340)  // hang a star: it is selected, and the tag shows
shoot("2-tag")
click(-700, 60)  // the sky: let go of it
click(174, 104)  // push the drawer in: the fronts are 51 apart now
shoot("3-closed")
click(174, 155); shoot("4-strings"); click(174, 155)
click(174, 206)
post(.mouseMoved, at(200, 502)); usleep(150_000)
post(.leftMouseDown, at(200, 502)); usleep(100_000)
for x in [210.0, 220, 230] { post(.leftMouseDragged, at(x, 502)); usleep(100_000) }
shoot("5-lights-slider-held")
post(.leftMouseUp, at(230, 502)); sleep(1)
click(174, 206)
click(174, 257); shoot("6-tree"); click(174, 257)
click(174, 308); shoot("7-sky")
click(278, window.height - titleBar - 32); sleep(1)
shoot("8-taken-down")
if !widget.isRunning { die("the widget exited") }
widget.terminate()
widget.waitUntilExit()
