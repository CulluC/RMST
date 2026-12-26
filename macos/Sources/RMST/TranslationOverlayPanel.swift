import AppKit

struct OverlayRenderState: Sendable {
    let translatedBlocks: [TranslatedTextBlock]
    let frameSize: CGSize
    let engineLabel: String
    let translateMs: Int
    let ocrMs: Int
    let errorMessage: String?
}

/// Transparent, borderless, non-activating, click-through overlay panel placed directly over
/// the selected screen region. Excluded from ScreenCaptureKit so RMST never reads its own overlay.
@MainActor
final class TranslationOverlayPanel: NSPanel {
    private let overlayView: TranslationOverlayView

    init(frame: CGRect) {
        self.overlayView = TranslationOverlayView(frame: NSRect(origin: .zero, size: frame.size))
        super.init(
            contentRect: frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )

        self.isOpaque = false
        self.backgroundColor = .clear
        self.hasShadow = false
        self.ignoresMouseEvents = true
        self.level = .floating
        self.hidesOnDeactivate = false
        self.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        self.contentView = overlayView
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    func updateFrameStats(_ stats: FrameStats, paused: Bool) {
        overlayView.stats = stats
        overlayView.paused = paused
        overlayView.needsDisplay = true
    }

    func updateRenderState(_ state: OverlayRenderState) {
        overlayView.renderState = state
        overlayView.needsDisplay = true
    }

    func setShowOriginal(_ showOriginal: Bool) {
        overlayView.showOriginal = showOriginal
        overlayView.needsDisplay = true
    }

    func updateStatusMessage(_ message: String) {
        overlayView.statusMessage = message
        overlayView.needsDisplay = true
    }
}

@MainActor
private final class TranslationOverlayView: NSView {
    var stats: FrameStats?
    var renderState: OverlayRenderState?
    var paused: Bool = false
    var showOriginal: Bool = false
    var statusMessage: String = L10n.statusStartingOverlay

    /// Top-left origin matching Rust `rmst-core` and ScreenCaptureKit pixel coordinates.
    override var isFlipped: Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.clear.setFill()
        bounds.fill()

        // Very subtle dashed outline marking the watched region.
        let borderRect = bounds.insetBy(dx: 1.0, dy: 1.0)
        let border = NSBezierPath(roundedRect: borderRect, xRadius: 4, yRadius: 4)
        border.lineWidth = 1.2
        border.setLineDash([5, 5], count: 2, phase: 0)
        (paused ? NSColor.systemOrange : NSColor.systemTeal).withAlphaComponent(0.42).setStroke()
        border.stroke()

        if let state = renderState, state.frameSize.width > 0, state.frameSize.height > 0 {
            let scaleX = bounds.width / state.frameSize.width
            let scaleY = bounds.height / state.frameSize.height

            for item in state.translatedBlocks {
                let b = item.original
                let viewRect = CGRect(
                    x: b.rect.origin.x * scaleX,
                    y: b.rect.origin.y * scaleY,
                    width: b.rect.size.width * scaleX,
                    height: b.rect.size.height * scaleY
                ).insetBy(dx: -5, dy: -3)
                drawTranslatedBlock(item, in: viewRect, scaleX: scaleX, scaleY: scaleY)
            }
        }

        if let err = renderState?.errorMessage, !err.isEmpty {
            drawErrorBanner(err)
        }
    }

    private func drawTranslatedBlock(
        _ item: TranslatedTextBlock,
        in rect: CGRect,
        scaleX: CGFloat,
        scaleY: CGFloat
    ) {
        let clamped = rect.intersection(bounds.insetBy(dx: 2, dy: 2))
        guard clamped.width > 8, clamped.height > 8 else { return }

        let text = showOriginal ? item.original.text : item.translatedText
        if text.isEmpty { return }

        let bgNSColor = item.original.bgColor.nsColor
        let fgNSColor = item.original.textColor.nsColor

        if let plate = item.original.repairedPlate, let cgCtx = NSGraphicsContext.current?.cgContext {
            // Draw the Rust-repaired, blurred, alpha-feathered background patch.
            // Because `isFlipped == true`, flip locally around the plate rect so the CGImage draws right-side up.
            let plateViewRect = CGRect(
                x: plate.rect.origin.x * scaleX,
                y: plate.rect.origin.y * scaleY,
                width: plate.rect.size.width * scaleX,
                height: plate.rect.size.height * scaleY
            )
            cgCtx.saveGState()
            cgCtx.translateBy(x: 0, y: plateViewRect.minY + plateViewRect.maxY)
            cgCtx.scaleBy(x: 1.0, y: -1.0)
            cgCtx.draw(plate.image, in: plateViewRect)
            cgCtx.restoreGState()
        } else {
            // Solid adaptive plate fallback when natural inpainting is disabled.
            NSGraphicsContext.current?.saveGraphicsState()
            let shadow = NSShadow()
            shadow.shadowColor = bgNSColor.withAlphaComponent(0.85)
            shadow.shadowBlurRadius = 6
            shadow.shadowOffset = .zero
            shadow.set()

            bgNSColor.setFill()
            let radius = min(10.0, max(4.0, clamped.height * 0.14))
            let plate = NSBezierPath(roundedRect: clamped, xRadius: radius, yRadius: radius)
            plate.fill()
            NSGraphicsContext.current?.restoreGraphicsState()
        }

        // Auto-fit font size so translated text stays readable and fits cleanly inside the block.
        let insetRect = clamped.insetBy(dx: 5, dy: 3)
        guard insetRect.width > 6, insetRect.height > 6 else { return }

        let preferredSize = max(11.0, min(28.0, CGFloat(item.original.glyphHeight) * scaleY * 0.84))
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineBreakMode = .byWordWrapping
        paragraph.alignment = item.original.lineCount > 1 ? .center : .left
        paragraph.lineSpacing = 1.5

        let (fittedFont, measuredHeight) = fitFont(
            text: text,
            in: insetRect.size,
            preferredSize: preferredSize,
            minSize: 9.5,
            paragraph: paragraph
        )

        let attrs: [NSAttributedString.Key: Any] = [
            .font: fittedFont,
            .foregroundColor: fgNSColor,
            .paragraphStyle: paragraph,
        ]

        let yOffset = max(0, (insetRect.height - measuredHeight) * 0.5)
        let drawRect = CGRect(
            x: insetRect.minX,
            y: insetRect.minY + yOffset,
            width: insetRect.width,
            height: max(insetRect.height - yOffset, measuredHeight)
        )

        (text as NSString).draw(
            with: drawRect,
            options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine],
            attributes: attrs
        )
    }

    private func fitFont(
        text: String,
        in size: CGSize,
        preferredSize: CGFloat,
        minSize: CGFloat,
        paragraph: NSParagraphStyle
    ) -> (NSFont, CGFloat) {
        var fontSize = preferredSize
        var lastHeight = size.height

        while fontSize >= minSize {
            let font = NSFont.systemFont(ofSize: fontSize, weight: .medium)
            let attrs: [NSAttributedString.Key: Any] = [
                .font: font,
                .paragraphStyle: paragraph,
            ]
            let box = (text as NSString).boundingRect(
                with: CGSize(width: size.width, height: .greatestFiniteMagnitude),
                options: [.usesLineFragmentOrigin, .usesFontLeading],
                attributes: attrs
            )
            lastHeight = ceil(box.height)
            if lastHeight <= size.height + 2.0 {
                return (font, lastHeight)
            }
            fontSize -= 1.0
        }

        return (NSFont.systemFont(ofSize: minSize, weight: .medium), min(lastHeight, size.height))
    }

    private func drawErrorBanner(_ message: String) {
        let text = L10n.bannerError(message)
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 11.5, weight: .medium),
            .foregroundColor: NSColor.white,
        ]
        let size = (text as NSString).size(withAttributes: attrs)
        let padX: CGFloat = 10
        let padY: CGFloat = 4
        let pillW = min(bounds.width - 12, size.width + padX * 2)
        let pillH = size.height + padY * 2
        let pill = CGRect(x: 6, y: 6, width: pillW, height: pillH)

        NSColor.systemRed.withAlphaComponent(0.88).setFill()
        NSBezierPath(roundedRect: pill, xRadius: 6, yRadius: 6).fill()
        (text as NSString).draw(
            with: CGRect(x: pill.minX + padX, y: pill.minY + padY, width: pillW - padX * 2, height: size.height + 2),
            options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine],
            attributes: attrs
        )
    }
}
