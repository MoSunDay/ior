// Resolves the floating CUI panel origin near the focused text caret or as a
// Siri-style bottom-center dock across multi-monitor setups, full-screen
// Spaces, and apps with broken caret rects.

import Cocoa
import InputMethodKit

enum CaretLocator {
    private static let verticalGap: CGFloat = 6
    private static let screenMargin: CGFloat = 8

    static func panelOrigin(
        for client: IMKTextInput?,
        panelSize: NSSize
    ) -> NSPoint {
        caretAlignedOrigin(
            for: client,
            panelSize: panelSize,
            shadowPadX: 0,
            shadowPadTop: 0,
            shadowPadBottom: 0
        )
    }

    static func targetBackingScale(for client: IMKTextInput?) -> CGFloat {
        let caretRect = queryCaretRect(client)
        let screen = screenContaining(caretRect.origin) ?? NSScreen.main
        let scale = screen?.backingScaleFactor ?? 2.0
        return max(1.0, min(3.0, scale))
    }

    static func caretAlignedOrigin(
        for client: IMKTextInput?,
        panelSize: NSSize,
        shadowPadX: CGFloat,
        shadowPadTop: CGFloat,
        shadowPadBottom: CGFloat = 28
    ) -> NSPoint {
        let caretRect = queryCaretRect(client)
        let screen = screenContaining(caretRect.origin) ?? NSScreen.main
        let bounds = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1280, height: 800)

        var x = caretRect.minX - shadowPadX
        let maxX = bounds.maxX - screenMargin - panelSize.width + shadowPadX
        let minX = bounds.minX + screenMargin - shadowPadX
        if x > maxX {
            x = maxX
        }
        if x < minX {
            x = minX
        }

        // macOS coordinates are bottom-up:
        // - Below caret: visible card top (`y + panelSize.height - shadowPadTop`)
        //   sits at `caretRect.minY - verticalGap`.
        // - Above caret: visible card bottom (`y + shadowPadBottom`) sits at
        //   `caretRect.maxY + verticalGap`.
        var y = caretRect.minY - verticalGap + shadowPadTop - panelSize.height
        if y + shadowPadBottom < bounds.minY + screenMargin {
            y = caretRect.maxY + verticalGap - shadowPadBottom
        }
        let maxY = bounds.maxY - screenMargin - panelSize.height + shadowPadTop
        let minY = bounds.minY + screenMargin - shadowPadBottom
        if y > maxY {
            y = maxY
        }
        if y < minY {
            y = minY
        }
        return NSPoint(x: floor(x), y: floor(y))
    }

    static func bottomCenterOrigin(
        for client: IMKTextInput?,
        panelSize: NSSize,
        bottomMargin: CGFloat = 42
    ) -> NSPoint {
        let caretRect = queryCaretRect(client)
        let screen = screenContaining(caretRect.origin) ?? NSScreen.main
        let bounds = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1280, height: 800)
        let x = bounds.minX + (bounds.width - panelSize.width) * 0.5
        let y = bounds.minY + bottomMargin
        let clampedX = max(bounds.minX + screenMargin, min(x, bounds.maxX - screenMargin - panelSize.width))
        let clampedY = max(bounds.minY + screenMargin, min(y, bounds.maxY - screenMargin - panelSize.height))
        return NSPoint(x: floor(clampedX), y: floor(clampedY))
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
