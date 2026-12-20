// Bare transparent non-activating macOS CUI overlay host (`NSPanel` + `CALayer`).
//
// Zero AppKit UI controls, zero `NSBezierPath`/`NSAttributedString` layout:
// every pixel of the liquid glass card, typography, candidate capsules, and
// 60fps Siri fluid orb & silk wave is produced by the shared Rust `ior-cui`
// renderer and presented directly via `CALayer.contents = CGImage`.

import Cocoa
import QuartzCore

final class CandidatePanel {
    private let panel: NSPanel
    private let surfaceView: CuiSurfaceView

    var onPointerMove: ((NSPoint) -> Void)? {
        get { surfaceView.onPointerMove }
        set { surfaceView.onPointerMove = newValue }
    }

    var onPointerLeave: (() -> Void)? {
        get { surfaceView.onPointerLeave }
        set { surfaceView.onPointerLeave = newValue }
    }

    var onPointerClick: ((NSPoint) -> Void)? {
        get { surfaceView.onPointerClick }
        set { surfaceView.onPointerClick = newValue }
    }

    init() {
        let view = CuiSurfaceView(frame: NSRect(x: 0, y: 0, width: 220, height: 72))
        let win = NSPanel(
            contentRect: view.frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        win.isFloatingPanel = true
        win.becomesKeyOnlyIfNeeded = true
        // Custom dual-layer drop shadow & Siri ambient bloom are rendered
        // directly in `ior-cui`'s premultiplied alpha channel.
        win.hasShadow = false
        win.isOpaque = false
        win.backgroundColor = .clear
        win.level = NSWindow.Level(rawValue: Int(CGWindowLevelForKey(.popUpMenuWindow)) + 1)
        win.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle, .stationary]
        win.contentView = view
        self.panel = win
        self.surfaceView = view
    }

    func backingScaleFactor() -> CGFloat {
        let scale = panel.screen?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2.0
        return max(1.0, min(3.0, scale))
    }

    func updateFrame(_ frame: CuiRenderedFrame, origin: NSPoint) {
        surfaceView.present(frame)
        if panel.ignoresMouseEvents != frame.voiceMode {
            panel.ignoresMouseEvents = frame.voiceMode
        }
        let targetRect = NSRect(origin: origin, size: frame.logicalSize)
        if panel.frame != targetRect {
            panel.setFrame(targetRect, display: true)
        }
        if !panel.isVisible {
            panel.orderFrontRegardless()
        }
    }

    func hide() {
        surfaceView.clear()
        panel.ignoresMouseEvents = false
        panel.orderOut(nil)
    }
}

private final class CuiSurfaceView: NSView {
    var onPointerMove: ((NSPoint) -> Void)?
    var onPointerLeave: (() -> Void)?
    var onPointerClick: ((NSPoint) -> Void)?

    private var trackingArea: NSTrackingArea?

    override var isFlipped: Bool { true }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor.clear.cgColor
        layer?.isOpaque = false
        layer?.contentsGravity = .resize
        updateTrackingArea()
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) not supported")
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        updateTrackingArea()
    }

    func present(_ rendered: CuiRenderedFrame) {
        let newSize = rendered.logicalSize
        if frame.size != newSize {
            frame = NSRect(origin: .zero, size: newSize)
            updateTrackingArea()
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer?.contentsScale = rendered.backingScale
        layer?.contents = rendered.image
        CATransaction.commit()
    }

    func clear() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer?.contents = nil
        CATransaction.commit()
    }

    private func updateTrackingArea() {
        if let existing = trackingArea {
            removeTrackingArea(existing)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func mouseMoved(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        onPointerMove?(pt)
    }

    override func mouseExited(with event: NSEvent) {
        onPointerLeave?()
    }

    override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        onPointerClick?(pt)
    }
}
