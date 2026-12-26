import AppKit

/// Compact draggable floating control bar docked at the top-left of the selected translation region.
/// Excluded from ScreenCaptureKit so moving it over the region never triggers self-capture.
@MainActor
final class FloatingControlBar: NSPanel {
    var onOrientationToggled: ((TextOrientation) -> Void)?
    var onSourceLanguageChanged: ((SourceLanguage) -> Void)?
    var onTargetLanguageChanged: ((TargetLanguage) -> Void)?
    var onProviderChanged: ((TranslationProviderKind) -> Void)?
    var onNaturalBackgroundToggled: ((Bool) -> Void)?
    var onToggleOriginal: (() -> Void)?
    var onTogglePause: (() -> Void)?
    var onToggleOverlayVisibility: (() -> Void)?
    var onOpenSettings: (() -> Void)?
    var onStop: (() -> Void)?

    private var currentOrientation: TextOrientation
    private var naturalBackgroundEnabled: Bool

    private let statusLabel = NSTextField(labelWithString: "")
    private let orientationButton = NSButton(title: "", target: nil, action: nil)
    private let sourceLangPopup = NSPopUpButton()
    private let arrowLabel = NSTextField(labelWithString: "→")
    private let targetLangPopup = NSPopUpButton()
    private let providerPopup = NSPopUpButton()
    private let inpaintButton = NSButton(title: "", target: nil, action: nil)
    private let originalButton = NSButton(title: "", target: nil, action: nil)
    private let pauseButton = NSButton(title: "", target: nil, action: nil)
    private let hideButton = NSButton(title: "", target: nil, action: nil)
    private let settingsButton = NSButton(title: "", target: nil, action: nil)
    private let stopButton = NSButton(title: "", target: nil, action: nil)

    init(anchorRect: CGRect, settings: TranslationSettings) {
        self.currentOrientation = settings.orientation
        self.naturalBackgroundEnabled = settings.naturalBackground
        let barSize = CGSize(width: 780, height: 36)
        let origin = FloatingControlBar.preferredOrigin(for: anchorRect, barSize: barSize)
        super.init(
            contentRect: CGRect(origin: origin, size: barSize),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )

        self.isOpaque = false
        self.backgroundColor = .clear
        self.hasShadow = true
        self.level = .floating
        self.hidesOnDeactivate = false
        self.isMovableByWindowBackground = true
        self.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]

        setupUI(size: barSize, settings: settings)
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    func syncSettings(_ settings: TranslationSettings) {
        currentOrientation = settings.orientation
        orientationButton.title = settings.orientation.shortName
        orientationButton.contentTintColor = settings.orientation.isVertical ? .systemTeal : nil

        naturalBackgroundEnabled = settings.naturalBackground
        inpaintButton.contentTintColor = settings.naturalBackground ? .systemTeal : nil

        rebuildLocalizedMenuItems(settings: settings)
    }

    func updateState(
        paused: Bool,
        overlayHidden: Bool,
        showingOriginal: Bool,
        engineStatus: String
    ) {
        statusLabel.stringValue = paused ? "● \(L10n.statusPaused)" : "● \(engineStatus)"
        statusLabel.textColor = paused ? .systemOrange : .systemGreen
        pauseButton.title = paused ? L10n.btnResume : L10n.btnPause
        hideButton.title = overlayHidden ? L10n.btnShow : L10n.btnHide
        originalButton.title = showingOriginal ? L10n.btnTranslated : L10n.btnOriginal
    }

    private func rebuildLocalizedMenuItems(settings: TranslationSettings) {
        sourceLangPopup.removeAllItems()
        for src in SourceLanguage.allCases {
            sourceLangPopup.addItem(withTitle: src.shortName)
        }
        if let idx = SourceLanguage.allCases.firstIndex(of: settings.sourceLanguage) {
            sourceLangPopup.selectItem(at: idx)
        }

        targetLangPopup.removeAllItems()
        for lang in TargetLanguage.allCases {
            targetLangPopup.addItem(withTitle: lang.shortName)
        }
        if let idx = TargetLanguage.allCases.firstIndex(of: settings.targetLanguage) {
            targetLangPopup.selectItem(at: idx)
        }

        providerPopup.removeAllItems()
        for p in TranslationProviderKind.allCases {
            providerPopup.addItem(withTitle: p.shortName)
        }
        if let idx = TranslationProviderKind.allCases.firstIndex(of: settings.provider) {
            providerPopup.selectItem(at: idx)
        }

        orientationButton.toolTip = L10n.tipOrientation
        sourceLangPopup.toolTip = L10n.tipSourceLang
        targetLangPopup.toolTip = L10n.tipTargetLang
        providerPopup.toolTip = L10n.tipProvider
        inpaintButton.title = L10n.btnBlend
        inpaintButton.toolTip = L10n.tipBlend
        originalButton.toolTip = L10n.tipOriginal
        pauseButton.toolTip = L10n.tipPause
        hideButton.toolTip = L10n.tipHide
        settingsButton.title = L10n.btnSettings
        stopButton.title = L10n.btnStop
    }

    private func setupUI(size: CGSize, settings: TranslationSettings) {
        let container = NSVisualEffectView(frame: NSRect(origin: .zero, size: size))
        container.material = .hudWindow
        container.blendingMode = .behindWindow
        container.state = .active
        container.wantsLayer = true
        container.layer?.cornerRadius = 10
        container.layer?.masksToBounds = true

        statusLabel.font = NSFont.monospacedSystemFont(ofSize: 10.5, weight: .semibold)
        statusLabel.textColor = .systemGreen
        statusLabel.lineBreakMode = .byTruncatingTail
        statusLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        configureButton(orientationButton, action: #selector(orientationClicked))

        sourceLangPopup.controlSize = .small
        sourceLangPopup.font = NSFont.systemFont(ofSize: 11)
        sourceLangPopup.target = self
        sourceLangPopup.action = #selector(sourceLangSelected)

        arrowLabel.font = NSFont.systemFont(ofSize: 11, weight: .medium)
        arrowLabel.textColor = .secondaryLabelColor

        targetLangPopup.controlSize = .small
        targetLangPopup.font = NSFont.systemFont(ofSize: 11)
        targetLangPopup.target = self
        targetLangPopup.action = #selector(targetLangSelected)

        providerPopup.controlSize = .small
        providerPopup.font = NSFont.systemFont(ofSize: 11)
        providerPopup.target = self
        providerPopup.action = #selector(providerSelected)

        configureButton(inpaintButton, action: #selector(inpaintClicked))
        configureButton(originalButton, action: #selector(originalClicked))
        configureButton(pauseButton, action: #selector(pauseClicked))
        configureButton(hideButton, action: #selector(hideClicked))
        configureButton(settingsButton, action: #selector(settingsClicked))
        configureButton(stopButton, action: #selector(stopClicked))
        stopButton.contentTintColor = .systemRed

        syncSettings(settings)
        updateState(paused: false, overlayHidden: false, showingOriginal: false, engineStatus: L10n.statusReady)

        let stack = NSStackView(views: [
            orientationButton,
            sourceLangPopup,
            arrowLabel,
            targetLangPopup,
            providerPopup,
            statusLabel,
            inpaintButton,
            originalButton,
            pauseButton,
            hideButton,
            settingsButton,
            stopButton,
        ])
        stack.orientation = .horizontal
        stack.alignment = .centerY
        stack.spacing = 4
        stack.edgeInsets = NSEdgeInsets(top: 4, left: 10, bottom: 4, right: 10)
        stack.translatesAutoresizingMaskIntoConstraints = false

        container.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            stack.topAnchor.constraint(equalTo: container.topAnchor),
            stack.bottomAnchor.constraint(equalTo: container.bottomAnchor),
        ])

        self.contentView = container
    }

    private func configureButton(_ button: NSButton, action: Selector) {
        button.bezelStyle = .recessed
        button.controlSize = .small
        button.font = NSFont.systemFont(ofSize: 11, weight: .medium)
        button.target = self
        button.action = action
    }

    @objc private func orientationClicked() {
        let next: TextOrientation = currentOrientation.isVertical ? .horizontal : .vertical
        currentOrientation = next
        orientationButton.title = next.shortName
        orientationButton.contentTintColor = next.isVertical ? .systemTeal : nil
        onOrientationToggled?(next)
    }

    @objc private func sourceLangSelected() {
        let idx = max(0, sourceLangPopup.indexOfSelectedItem)
        guard idx < SourceLanguage.allCases.count else { return }
        onSourceLanguageChanged?(SourceLanguage.allCases[idx])
    }

    @objc private func targetLangSelected() {
        let idx = max(0, targetLangPopup.indexOfSelectedItem)
        guard idx < TargetLanguage.allCases.count else { return }
        onTargetLanguageChanged?(TargetLanguage.allCases[idx])
    }

    @objc private func providerSelected() {
        let idx = max(0, providerPopup.indexOfSelectedItem)
        guard idx < TranslationProviderKind.allCases.count else { return }
        onProviderChanged?(TranslationProviderKind.allCases[idx])
    }

    @objc private func inpaintClicked() {
        naturalBackgroundEnabled.toggle()
        inpaintButton.contentTintColor = naturalBackgroundEnabled ? .systemTeal : nil
        onNaturalBackgroundToggled?(naturalBackgroundEnabled)
    }

    @objc private func originalClicked() { onToggleOriginal?() }
    @objc private func pauseClicked() { onTogglePause?() }
    @objc private func hideClicked() { onToggleOverlayVisibility?() }
    @objc private func settingsClicked() { onOpenSettings?() }
    @objc private func stopClicked() { onStop?() }

    private static func preferredOrigin(for anchor: CGRect, barSize: CGSize) -> CGPoint {
        let screenFrame = NSScreen.screens.first(where: { $0.frame.intersects(anchor) })?.visibleFrame
            ?? NSScreen.main?.visibleFrame
            ?? CGRect(x: 0, y: 0, width: 1280, height: 800)

        let gap: CGFloat = 8
        let aboveY = anchor.maxY + gap
        let belowY = anchor.minY - barSize.height - gap
        let y = (aboveY + barSize.height <= screenFrame.maxY) ? aboveY : max(screenFrame.minY + 4, belowY)
        let x = max(screenFrame.minX + 4, min(anchor.minX, screenFrame.maxX - barSize.width - 4))
        return CGPoint(x: x, y: y)
    }
}
