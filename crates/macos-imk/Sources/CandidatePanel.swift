// Custom floating AppKit candidate & voice preview panel for macOS.
// Renders preedit, auxiliary line (voice hints / live transcript / delete
// mode / mode switch hints / error messages), numbered candidates with
// hover highlight and click-to-select/delete, and page indicator.

import Cocoa

struct VoiceRow {
    let label: String
    let body: String
}

struct PanelSnapshot {
    let preedit: String
    let aux: String
    let voiceHeaderBadge: String
    let voiceHeaderHint: String
    let voiceRows: [VoiceRow]
    let candidates: [String]
    let candidatesVisible: Bool
    let pageCurrent: UInt32
    let pageTotal: UInt32
    let isError: Bool
    let deleteMode: Bool
}

final class CandidatePanel {
    private let panel: NSPanel
    private let contentView: CandidatePanelView

    var onSelectCandidate: ((UInt32) -> Void)? {
        get { contentView.onSelectCandidate }
        set { contentView.onSelectCandidate = newValue }
    }

    init() {
        let view = CandidatePanelView(frame: NSRect(x: 0, y: 0, width: 220, height: 64))
        let win = NSPanel(
            contentRect: view.frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        win.isFloatingPanel = true
        win.becomesKeyOnlyIfNeeded = true
        win.hasShadow = true
        win.isOpaque = false
        win.backgroundColor = .clear
        win.level = NSWindow.Level(rawValue: Int(CGWindowLevelForKey(.popUpMenuWindow)) + 1)
        win.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle, .stationary]
        win.contentView = view
        self.panel = win
        self.contentView = view
    }

    func update(_ snapshot: PanelSnapshot, near originProvider: (NSSize) -> NSPoint) {
        let size = contentView.apply(snapshot)
        let origin = originProvider(size)
        panel.setFrame(NSRect(origin: origin, size: size), display: true)
        panel.orderFrontRegardless()
    }

    func hide() {
        panel.orderOut(nil)
    }
}

private final class CandidatePanelView: NSView {
    var onSelectCandidate: ((UInt32) -> Void)?

    private var snapshot = PanelSnapshot(
        preedit: "", aux: "", voiceHeaderBadge: "", voiceHeaderHint: "", voiceRows: [],
        candidates: [], candidatesVisible: false, pageCurrent: 0, pageTotal: 0,
        isError: false, deleteMode: false
    )
    private var candidateRects: [NSRect] = []
    private var hoveredIndex: Int?
    private var trackingArea: NSTrackingArea?

    private let padX: CGFloat = 12
    private let padY: CGFloat = 8
    private let rowGap: CGFloat = 5
    private let itemGap: CGFloat = 12
    private let cornerRadius: CGFloat = 9
    private let maxWidth: CGFloat = 560

    override var isFlipped: Bool { true }

    func apply(_ next: PanelSnapshot) -> NSSize {
        snapshot = next
        hoveredIndex = nil
        let size = layoutSize()
        frame = NSRect(origin: .zero, size: size)
        updateTrackingArea()
        needsDisplay = true
        return size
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

    private func preeditAttrs() -> [NSAttributedString.Key: Any] {
        [
            .font: NSFont.systemFont(ofSize: 15, weight: .medium),
            .foregroundColor: snapshot.isError ? NSColor.systemRed : NSColor.labelColor,
        ]
    }

    private func auxAttrs() -> [NSAttributedString.Key: Any] {
        [
            .font: NSFont.systemFont(ofSize: 12, weight: .regular),
            .foregroundColor: snapshot.deleteMode ? NSColor.systemOrange : NSColor.secondaryLabelColor,
        ]
    }

    private func candAttrs(highlighted: Bool) -> [NSAttributedString.Key: Any] {
        [
            .font: NSFont.systemFont(ofSize: 15, weight: .regular),
            .foregroundColor: highlighted ? NSColor.selectedMenuItemTextColor : NSColor.labelColor,
        ]
    }

    private func pageAttrs() -> [NSAttributedString.Key: Any] {
        [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular),
            .foregroundColor: NSColor.tertiaryLabelColor,
        ]
    }

    private func layoutSize() -> NSSize {
        candidateRects.removeAll(keepingCapacity: true)
        var y = padY
        var width: CGFloat = 120
        let contentMaxW = maxWidth - padX * 2

        if !snapshot.voiceHeaderBadge.isEmpty {
            let header = snapshot.voiceHeaderBadge + snapshot.voiceHeaderHint
            let sz = measure(header, attrs: preeditAttrs(), maxW: contentMaxW)
            width = max(width, sz.width + padX * 2)
            y += sz.height + rowGap
            for row in snapshot.voiceRows {
                let text = row.label + row.body
                let rsz = measure(text, attrs: preeditAttrs(), maxW: contentMaxW)
                width = max(width, rsz.width + padX * 2)
                y += rsz.height + rowGap
            }
            y -= rowGap
            return NSSize(width: min(ceil(width), maxWidth), height: ceil(max(y + padY, 34)))
        }

        if !snapshot.preedit.isEmpty {
            let sz = measure(snapshot.preedit, attrs: preeditAttrs(), maxW: contentMaxW)
            width = max(width, sz.width + padX * 2)
            y += sz.height + rowGap
        }
        if !snapshot.aux.isEmpty {
            let sz = measure(snapshot.aux, attrs: auxAttrs(), maxW: contentMaxW)
            width = max(width, sz.width + padX * 2)
            y += sz.height + rowGap
        }
        if snapshot.candidatesVisible && !snapshot.candidates.isEmpty {
            var x = padX
            var rowH: CGFloat = 22
            for (idx, word) in snapshot.candidates.enumerated() {
                let label = "\(idx + 1). \(word)"
                let sz = (label as NSString).size(withAttributes: candAttrs(highlighted: false))
                let pill = NSRect(x: x - 4, y: y - 2, width: sz.width + 8, height: sz.height + 4)
                candidateRects.append(pill)
                x += sz.width + itemGap
                rowH = max(rowH, sz.height + 4)
            }
            if snapshot.pageTotal > 1 {
                let p = "\(snapshot.pageCurrent)/\(snapshot.pageTotal)"
                let psz = (p as NSString).size(withAttributes: pageAttrs())
                x += psz.width + 4
            }
            width = max(width, x - itemGap + padX)
            y += rowH
        } else if y > padY {
            y -= rowGap
        }

        let height = max(y + padY, 34)
        return NSSize(width: min(ceil(width), maxWidth), height: ceil(height))
    }

    private func measure(_ text: String, attrs: [NSAttributedString.Key: Any], maxW: CGFloat) -> NSSize {
        let rect = (text as NSString).boundingRect(
            with: NSSize(width: maxW, height: 180),
            options: [.usesLineFragmentOrigin, .usesFontLeading],
            attributes: attrs
        )
        return NSSize(width: ceil(rect.width), height: ceil(rect.height))
    }

    override func draw(_ dirtyRect: NSRect) {
        let bgPath = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5),
                                  xRadius: cornerRadius, yRadius: cornerRadius)
        NSColor.windowBackgroundColor.withAlphaComponent(0.96).setFill()
        bgPath.fill()
        NSColor.separatorColor.withAlphaComponent(0.6).setStroke()
        bgPath.lineWidth = 1
        bgPath.stroke()

        var y = padY
        let textMaxW = bounds.width - padX * 2

        if !snapshot.voiceHeaderBadge.isEmpty {
            let header = NSMutableAttributedString(
                string: snapshot.voiceHeaderBadge,
                attributes: [
                    .font: NSFont.systemFont(ofSize: 13, weight: .semibold),
                    .foregroundColor: snapshot.isError ? NSColor.systemRed : NSColor.labelColor,
                ]
            )
            header.append(NSAttributedString(string: snapshot.voiceHeaderHint, attributes: auxAttrs()))
            let hRect = header.boundingRect(
                with: NSSize(width: textMaxW, height: 60),
                options: [.usesLineFragmentOrigin, .usesFontLeading]
            )
            header.draw(in: NSRect(x: padX, y: y, width: textMaxW, height: ceil(hRect.height)))
            y += ceil(hRect.height) + rowGap

            for row in snapshot.voiceRows {
                let line = NSMutableAttributedString()
                if !row.label.isEmpty {
                    line.append(NSAttributedString(
                        string: row.label,
                        attributes: [
                            .font: NSFont.systemFont(ofSize: 14, weight: .semibold),
                            .foregroundColor: NSColor.secondaryLabelColor,
                        ]
                    ))
                }
                line.append(NSAttributedString(
                    string: row.body,
                    attributes: [
                        .font: NSFont.systemFont(ofSize: 14, weight: .regular),
                        .foregroundColor: snapshot.isError ? NSColor.systemRed : NSColor.labelColor,
                    ]
                ))
                let rRect = line.boundingRect(
                    with: NSSize(width: textMaxW, height: 180),
                    options: [.usesLineFragmentOrigin, .usesFontLeading]
                )
                line.draw(in: NSRect(x: padX, y: y, width: textMaxW, height: ceil(rRect.height)))
                y += ceil(rRect.height) + rowGap
            }
            return
        }

        if !snapshot.preedit.isEmpty {
            let attrs = preeditAttrs()
            let sz = measure(snapshot.preedit, attrs: attrs, maxW: textMaxW)
            (snapshot.preedit as NSString).draw(
                in: NSRect(x: padX, y: y, width: textMaxW, height: sz.height),
                withAttributes: attrs
            )
            y += sz.height + rowGap
        }
        if !snapshot.aux.isEmpty {
            let attrs = auxAttrs()
            let sz = measure(snapshot.aux, attrs: attrs, maxW: textMaxW)
            (snapshot.aux as NSString).draw(
                in: NSRect(x: padX, y: y, width: textMaxW, height: sz.height),
                withAttributes: attrs
            )
            y += sz.height + rowGap
        }
        if snapshot.candidatesVisible && !snapshot.candidates.isEmpty {
            for (idx, word) in snapshot.candidates.enumerated() where idx < candidateRects.count {
                let pill = candidateRects[idx]
                let isSelected = (hoveredIndex == idx) || (hoveredIndex == nil && idx == 0)
                if isSelected {
                    let color = snapshot.deleteMode ? NSColor.systemRed : NSColor.controlAccentColor
                    color.setFill()
                    NSBezierPath(roundedRect: pill, xRadius: 5, yRadius: 5).fill()
                }
                let label = "\(idx + 1). \(word)"
                (label as NSString).draw(
                    at: NSPoint(x: pill.minX + 4, y: pill.minY + 2),
                    withAttributes: candAttrs(highlighted: isSelected)
                )
            }
            if snapshot.pageTotal > 1 {
                let p = "\(snapshot.pageCurrent)/\(snapshot.pageTotal)"
                let attrs = pageAttrs()
                let psz = (p as NSString).size(withAttributes: attrs)
                (p as NSString).draw(
                    at: NSPoint(x: bounds.width - padX - psz.width, y: y + 3),
                    withAttributes: attrs
                )
            }
        }
    }

    override func mouseMoved(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        let next = candidateRects.firstIndex { $0.contains(pt) }
        if next != hoveredIndex {
            hoveredIndex = next
            needsDisplay = true
        }
    }

    override func mouseExited(with event: NSEvent) {
        if hoveredIndex != nil {
            hoveredIndex = nil
            needsDisplay = true
        }
    }

    override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        if let idx = candidateRects.firstIndex(where: { $0.contains(pt) }) {
            onSelectCandidate?(UInt32(idx))
        }
    }
}
