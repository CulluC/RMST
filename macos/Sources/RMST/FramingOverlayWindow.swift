import AppKit
import CoreGraphics

struct SelectedRegion: Sendable {
    let displayID: CGDirectDisplayID
    /// Global Cocoa screen coordinates (origin bottom-left of primary screen, in points).
    let cocoaRect: CGRect
    /// ScreenCaptureKit display-local coordinates (origin top-left of target display, in points).
    let sourceRect: CGRect
    /// Physical pixel width/height matching Retina backing scale.
    let pixelWidth: Int
    let pixelHeight: Int
    let scaleFactor: CGFloat
}

@MainActor
final class FramingCoordinator {
    private var windows: [FramingOverlayWindow] = []
    private var onComplete: ((SelectedRegion?) -> Void)?

    func beginSelection(completion: @escaping (SelectedRegion?) -> Void) {
        cancel()
        self.onComplete = completion

        NSCursor.crosshair.push()
        for screen in NSScreen.screens {
            let window = FramingOverlayWindow(screen: screen) { [weak self] region in
                self?.finish(with: region)
            }
            windows.append(window)
            window.makeKeyAndOrderFront(nil)
        }
        NSApp.activate(ignoringOtherApps: true)
    }

    func cancel() {
        finish(with: nil)
    }

    private func finish(with region: SelectedRegion?) {
        guard !windows.isEmpty || onComplete != nil else { return }
        for window in windows {
            window.orderOut(nil)
        }
        windows.removeAll()
        NSCursor.pop()
        let callback = onComplete
        onComplete = nil
        callback?(region)
    }
}

@MainActor
private final class FramingOverlayWindow: NSPanel {
    private let targetScreen: NSScreen
    private let onFinish: (SelectedRegion?) -> Void

    init(screen: NSScreen, onFinish: @escaping (SelectedRegion?) -> Void) {
        self.targetScreen = screen
        self.onFinish = onFinish
        super.init(
            contentRect: screen.frame,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        self.level = .screenSaver
        self.isOpaque = false
        self.backgroundColor = .clear
        self.hasShadow = false
        self.ignoresMouseEvents = false
        self.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        self.setFrame(screen.frame, display: true)

        let canvas = FramingCanvasView(frame: NSRect(origin: .zero, size: screen.frame.size))
        canvas.onSelectionFinished = { [weak self] localRect in
            self?.handleSelection(localRect: localRect)
        }
        canvas.onCancel = { [weak self] in
            self?.onFinish(nil)
        }
        self.contentView = canvas
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { // ESC
            onFinish(nil)
            return
        }
        super.keyDown(with: event)
    }

    private func handleSelection(localRect: CGRect?) {
        guard let localRect, localRect.width >= 24, localRect.height >= 24 else {
            onFinish(nil)
            return
        }

        let screenFrame = targetScreen.frame
        let cocoaRect = CGRect(
            x: screenFrame.minX + localRect.minX,
            y: screenFrame.minY + localRect.minY,
            width: localRect.width,
            height: localRect.height
        )

        // Convert from Cocoa bottom-left to ScreenCaptureKit display-local top-left.
        let sourceRect = CGRect(
            x: localRect.minX,
            y: screenFrame.height - localRect.maxY,
            width: localRect.width,
            height: localRect.height
        )

        let scale = targetScreen.backingScaleFactor
        let rawWidth = max(2, Int((localRect.width * scale).rounded()))
        let rawHeight = max(2, Int((localRect.height * scale).rounded()))
        // Keep even dimensions for GPU pixel surface compatibility.
        let pixelWidth = (rawWidth + 1) & ~1
        let pixelHeight = (rawHeight + 1) & ~1

        let displayID = (targetScreen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)
            .map { CGDirectDisplayID($0.uint32Value) } ?? CGMainDisplayID()

        let region = SelectedRegion(
            displayID: displayID,
            cocoaRect: cocoaRect,
            sourceRect: sourceRect,
            pixelWidth: pixelWidth,
            pixelHeight: pixelHeight,
            scaleFactor: scale
        )
        onFinish(region)
    }
}

@MainActor
private final class FramingCanvasView: NSView {
    var onSelectionFinished: ((CGRect?) -> Void)?
    var onCancel: (() -> Void)?

    private var dragStart: CGPoint?
    private var dragCurrent: CGPoint?

    private var currentRect: CGRect? {
        guard let start = dragStart, let current = dragCurrent else { return nil }
        return CGRect(
            x: min(start.x, current.x),
            y: min(start.y, current.y),
            width: abs(current.x - start.x),
            height: abs(current.y - start.y)
        )
    }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: .crosshair)
    }

    override func mouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        dragStart = point
        dragCurrent = point
        needsDisplay = true
    }

    override func mouseDragged(with event: NSEvent) {
        dragCurrent = convert(event.locationInWindow, from: nil)
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        dragCurrent = convert(event.locationInWindow, from: nil)
        let rect = currentRect
        dragStart = nil
        dragCurrent = nil
        needsDisplay = true
        onSelectionFinished?(rect)
    }

    override func rightMouseDown(with event: NSEvent) {
        onCancel?()
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.black.withAlphaComponent(0.28).setFill()
        bounds.fill()

        if let rect = currentRect, rect.width > 1, rect.height > 1 {
            // Clear dimming inside the selected region so the user sees the real content clearly.
            NSGraphicsContext.current?.saveGraphicsState()
            NSColor.clear.setFill()
            rect.fill(using: .copy)
            NSGraphicsContext.current?.restoreGraphicsState()

            let border = NSBezierPath(rect: rect.insetBy(dx: 0.5, dy: 0.5))
            border.lineWidth = 2.0
            NSColor.systemTeal.setStroke()
            border.stroke()

            let label = "\(Int(rect.width)) × \(Int(rect.height)) pt"
            drawBadge(text: label, near: CGPoint(x: rect.minX, y: rect.maxY + 8))
        } else {
            drawCenteredHint(text: L10n.framingHint)
        }
    }

    private func drawBadge(text: String, near origin: CGPoint) {
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedSystemFont(ofSize: 12, weight: .semibold),
            .foregroundColor: NSColor.white,
        ]
        let size = (text as NSString).size(withAttributes: attrs)
        let padX: CGFloat = 8
        let padY: CGFloat = 4
        var pill = CGRect(
            x: origin.x,
            y: min(origin.y, bounds.maxY - size.height - padY * 2 - 8),
            width: size.width + padX * 2,
            height: size.height + padY * 2
        )
        pill.origin.x = max(8, min(pill.origin.x, bounds.maxX - pill.width - 8))

        NSColor.black.withAlphaComponent(0.75).setFill()
        NSBezierPath(roundedRect: pill, xRadius: 5, yRadius: 5).fill()
        (text as NSString).draw(at: CGPoint(x: pill.minX + padX, y: pill.minY + padY), withAttributes: attrs)
    }

    private func drawCenteredHint(text: String) {
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 15, weight: .medium),
            .foregroundColor: NSColor.white,
        ]
        let size = (text as NSString).size(withAttributes: attrs)
        let padX: CGFloat = 16
        let padY: CGFloat = 10
        let pill = CGRect(
            x: (bounds.width - size.width) / 2 - padX,
            y: bounds.height * 0.72,
            width: size.width + padX * 2,
            height: size.height + padY * 2
        )
        NSColor.black.withAlphaComponent(0.72).setFill()
        NSBezierPath(roundedRect: pill, xRadius: 8, yRadius: 8).fill()
        (text as NSString).draw(at: CGPoint(x: pill.minX + padX, y: pill.minY + padY), withAttributes: attrs)
    }
}
