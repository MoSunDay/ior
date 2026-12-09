// Resolves the floating panel origin near the focused text caret across
// multi-monitor setups, full-screen Spaces, and apps with broken caret rects.

import Cocoa
import InputMethodKit

enum CaretLocator {
    private static let verticalGap: CGFloat = 6
    private static let screenMargin: CGFloat = 8

    static func panelOrigin(
        for client: IMKTextInput?,
        panelSize: NSSize
    ) -> NSPoint {
        let caretRect = queryCaretRect(client)
        let screen = screenContaining(caretRect.origin) ?? NSScreen.main
        let bounds = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1280, height: 800)

        var x = caretRect.minX
        if x + panelSize.width > bounds.maxX - screenMargin {
            x = bounds.maxX - screenMargin - panelSize.width
        }
        if x < bounds.minX + screenMargin {
            x = bounds.minX + screenMargin
        }

        // Prefer placing below the caret line; flip above if near bottom edge.
        var y = caretRect.minY - verticalGap - panelSize.height
        if y < bounds.minY + screenMargin {
            y = caretRect.maxY + verticalGap
        }
        if y + panelSize.height > bounds.maxY - screenMargin {
            y = bounds.maxY - screenMargin - panelSize.height
        }
        return NSPoint(x: floor(x), y: floor(y))
    }

    private static func queryCaretRect(_ client: IMKTextInput?) -> NSRect {
        if let client = client {
            var lineRect = NSRect.zero
            let _ = client.attributes(forCharacterIndex: 0, lineHeightRectangle: &lineRect)
            if lineRect.width > 0 || lineRect.height > 0 || lineRect.origin != .zero {
                return lineRect
            }
        }
        // Fallback for Electron/terminal apps that report a zero rect.
        let mouse = NSEvent.mouseLocation
        return NSRect(x: mouse.x, y: mouse.y - 20, width: 1, height: 18)
    }

    private static func screenContaining(_ point: NSPoint) -> NSScreen? {
        for screen in NSScreen.screens {
            if screen.frame.contains(point) {
                return screen
            }
        }
        return NSScreen.screens.first
    }
}
