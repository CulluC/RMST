import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private var statusItem: NSStatusItem?
    private var stopMenuItem: NSMenuItem?

    private let coreSession = CoreSession()
    private let framingCoordinator = FramingCoordinator()
    private lazy var captureBackend = ScreenCaptureBackend(coreSession: coreSession)
    private lazy var translator = TranslatorService(coreSession: coreSession)
    private var hotKeyManager: GlobalHotKeyManager?
    private var settingsWindowController: SettingsWindowController?

    private var overlayPanel: TranslationOverlayPanel?
    private var controlBar: FloatingControlBar?
    private var overlayHidden = false
    private var showingOriginal = false

    private var lastOcrSnapshot: OcrPassSnapshot?
    private var lastRenderState: OverlayRenderState?
    private var translationGeneration: UInt64 = 0
    private var translationTask: Task<Void, Never>?
    private var currentEngineStatus = L10n.statusReady

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
        setupMenuBar()
        wireCaptureCallbacks()
        setupGlobalHotKeys()
    }

    func applicationWillTerminate(_ notification: Notification) {
        hotKeyManager?.unregisterAll()
        translationTask?.cancel()
        let backend = captureBackend
        Task {
            await backend.stop()
        }
    }

    private func setupGlobalHotKeys() {
        let manager = GlobalHotKeyManager { [weak self] action in
            guard let self else { return }
            switch action {
            case .selectRegion:
                self.startFramingAction()
            case .togglePause:
                if self.overlayPanel != nil { self.togglePause() }
            case .toggleHide:
                if self.overlayPanel != nil { self.toggleOverlayVisibility() }
            case .toggleOriginal:
                if self.overlayPanel != nil { self.toggleOriginal() }
            }
        }
        manager.registerAll()
        self.hotKeyManager = manager
    }

    private func setupMenuBar() {
        let item = statusItem ?? NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let button = item.button {
            if let icon = loadMenuBarIcon() {
                button.image = icon
                button.imagePosition = .imageOnly
                button.title = ""
            } else {
                button.image = nil
                button.title = "RMST"
            }
            button.toolTip = L10n.menuTooltip
        }
        self.statusItem = item
        rebuildMenu()
    }

    private func loadMenuBarIcon() -> NSImage? {
        let targetSize = NSSize(width: 25, height: 18)

        // Bundle.main.image(forResource:) automatically pairs MenuBarIcon.png + @2x + @3x representations.
        if let bundled = Bundle.main.image(forResource: NSImage.Name("MenuBarIcon")) {
            bundled.size = targetSize
            bundled.isTemplate = false
            bundled.accessibilityDescription = "RMST"
            return bundled
        }

        // Fallback for running unpackaged binary during development.
        let fm = FileManager.default
        let fallbackCandidates = [
            URL(fileURLWithPath: fm.currentDirectoryPath)
                .appendingPathComponent("macos/Resources/MenuBarIcon@2x.png"),
            Bundle.main.executableURL?
                .deletingLastPathComponent()
                .appendingPathComponent("../Resources/MenuBarIcon@2x.png"),
        ].compactMap { $0 }

        for url in fallbackCandidates where fm.fileExists(atPath: url.path) {
            if let img = NSImage(contentsOf: url) {
                img.size = targetSize
                img.isTemplate = false
                img.accessibilityDescription = "RMST"
                return img
            }
        }
        return nil
    }

    private func rebuildMenu() {
        guard let item = statusItem else { return }
        item.button?.toolTip = L10n.menuTooltip

        let menu = NSMenu()

        let selectItem = NSMenuItem(
            title: L10n.menuSelectRegion,
            action: #selector(startFramingAction),
            keyEquivalent: ""
        )
        selectItem.target = self
        menu.addItem(selectItem)

        let stopItem = NSMenuItem(
            title: L10n.menuStopSession,
            action: #selector(stopSessionAction),
            keyEquivalent: ""
        )
        stopItem.target = self
        stopItem.isEnabled = (overlayPanel != nil)
        menu.addItem(stopItem)
        self.stopMenuItem = stopItem

        let shortcutHint = NSMenuItem(
            title: L10n.menuHotkeyHint,
            action: nil,
            keyEquivalent: ""
        )
        shortcutHint.isEnabled = false
        menu.addItem(shortcutHint)

        menu.addItem(.separator())

        let settingsItem = NSMenuItem(
            title: L10n.menuSettings,
            action: #selector(openSettingsAction),
            keyEquivalent: ","
        )
        settingsItem.target = self
        menu.addItem(settingsItem)

        let versionItem = NSMenuItem(
            title: "Core: \(CoreBridge.version())",
            action: nil,
            keyEquivalent: ""
        )
        versionItem.isEnabled = false
        menu.addItem(versionItem)

        menu.addItem(.separator())

        let quitItem = NSMenuItem(
            title: L10n.menuQuit,
            action: #selector(quitAction),
            keyEquivalent: "q"
        )
        quitItem.target = self
        menu.addItem(quitItem)

        item.menu = menu
    }

    private func wireCaptureCallbacks() {
        captureBackend.onFrameStats = { [weak self] stats, _ in
            Task { @MainActor [weak self] in
                guard let self else { return }
                let paused = self.captureBackend.isPaused()
                self.overlayPanel?.updateFrameStats(stats, paused: paused)
            }
        }

        captureBackend.onOcrResult = { [weak self] snapshot in
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.handleOcrSnapshot(snapshot)
            }
        }

        captureBackend.onError = { [weak self] message in
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.overlayPanel?.updateStatusMessage(L10n.captureInterrupted(message))
            }
        }
    }

    private func handleOcrSnapshot(_ snapshot: OcrPassSnapshot) {
        lastOcrSnapshot = snapshot

        if snapshot.blocks.isEmpty {
            translationGeneration &+= 1
            translationTask?.cancel()
            let empty = OverlayRenderState(
                translatedBlocks: [],
                frameSize: snapshot.frameSize,
                engineLabel: SettingsStore.shared.current.provider.shortName,
                translateMs: 0,
                ocrMs: snapshot.elapsedMs,
                errorMessage: nil
            )
            lastRenderState = empty
            overlayPanel?.updateRenderState(empty)
            currentEngineStatus = L10n.statusNoText
            refreshControlBar()
            return
        }

        if !snapshot.textChanged,
           let previous = lastRenderState,
           previous.errorMessage == nil,
           previous.translatedBlocks.count == snapshot.blocks.count {
            let updatedBlocks = zip(snapshot.blocks, previous.translatedBlocks).map { freshOcr, oldTrans in
                TranslatedTextBlock(
                    original: freshOcr,
                    translatedText: oldTrans.translatedText,
                    untranslated: oldTrans.untranslated
                )
            }
            let refreshed = OverlayRenderState(
                translatedBlocks: updatedBlocks,
                frameSize: snapshot.frameSize,
                engineLabel: previous.engineLabel,
                translateMs: previous.translateMs,
                ocrMs: snapshot.elapsedMs,
                errorMessage: nil
            )
            lastRenderState = refreshed
            overlayPanel?.updateRenderState(refreshed)
            return
        }

        triggerTranslation(for: snapshot)
    }

    private func triggerTranslation(for snapshot: OcrPassSnapshot) {
        translationGeneration &+= 1
        let expectedGen = translationGeneration
        translationTask?.cancel()

        let settings = SettingsStore.shared.current
        currentEngineStatus = L10n.statusTranslating
        refreshControlBar()

        let service = translator
        translationTask = Task { [weak self] in
            let batch = await service.translate(blocks: snapshot.blocks, settings: settings)
            await MainActor.run { [weak self] in
                guard let self, self.translationGeneration == expectedGen else { return }
                let state = OverlayRenderState(
                    translatedBlocks: batch.blocks,
                    frameSize: snapshot.frameSize,
                    engineLabel: batch.engineLabel,
                    translateMs: batch.elapsedMs,
                    ocrMs: snapshot.elapsedMs,
                    errorMessage: batch.errorMessage
                )
                self.lastRenderState = state
                self.overlayPanel?.updateRenderState(state)
                if batch.errorMessage != nil {
                    self.currentEngineStatus = L10n.statusFailed
                } else {
                    self.currentEngineStatus = "\(batch.engineLabel) \(batch.elapsedMs)ms"
                }
                self.refreshControlBar()
            }
        }
    }

    @objc private func startFramingAction() {
        Task {
            await stopSession()
            framingCoordinator.beginSelection { [weak self] region in
                guard let self, let region else { return }
                Task { @MainActor in
                    await self.startSession(region: region)
                }
            }
        }
    }

    @objc private func stopSessionAction() {
        Task {
            await stopSession()
        }
    }

    @objc private func openSettingsAction() {
        if settingsWindowController == nil {
            let controller = SettingsWindowController(translator: translator)
            controller.onSettingsChanged = { [weak self] updated in
                guard let self else { return }
                self.rebuildMenu()
                self.controlBar?.syncSettings(updated)
                self.refreshControlBar()
                self.captureBackend.updateOcrConfig(
                    sourceLanguage: updated.sourceLanguage,
                    orientation: updated.orientation,
                    enableInpaint: updated.naturalBackground
                )
                if let snapshot = self.lastOcrSnapshot, !snapshot.blocks.isEmpty {
                    self.triggerTranslation(for: snapshot)
                }
            }
            settingsWindowController = controller
        }
        settingsWindowController?.showAndFocus()
    }

    private func startSession(region: SelectedRegion) async {
        overlayHidden = false
        showingOriginal = false
        lastOcrSnapshot = nil
        lastRenderState = nil
        currentEngineStatus = L10n.statusWatching

        let panel = TranslationOverlayPanel(frame: region.cocoaRect)
        panel.orderFrontRegardless()
        self.overlayPanel = panel

        let settings = SettingsStore.shared.current
        captureBackend.updateOcrConfig(
            sourceLanguage: settings.sourceLanguage,
            orientation: settings.orientation,
            enableInpaint: settings.naturalBackground
        )

        let bar = FloatingControlBar(anchorRect: region.cocoaRect, settings: settings)
        bar.onOrientationToggled = { [weak self] orientation in
            self?.changeOrientation(orientation)
        }
        bar.onSourceLanguageChanged = { [weak self] source in
            self?.changeSourceLanguage(source)
        }
        bar.onNaturalBackgroundToggled = { [weak self] enabled in
            self?.changeNaturalBackground(enabled)
        }
        bar.onTogglePause = { [weak self] in
            self?.togglePause()
        }
        bar.onToggleOverlayVisibility = { [weak self] in
            self?.toggleOverlayVisibility()
        }
        bar.onToggleOriginal = { [weak self] in
            self?.toggleOriginal()
        }
        bar.onProviderChanged = { [weak self] provider in
            self?.changeProvider(provider)
        }
        bar.onTargetLanguageChanged = { [weak self] lang in
            self?.changeTargetLanguage(lang)
        }
        bar.onOpenSettings = { [weak self] in
            self?.openSettingsAction()
        }
        bar.onStop = { [weak self] in
            Task { @MainActor in
                await self?.stopSession()
            }
        }
        bar.orderFrontRegardless()
        self.controlBar = bar
        self.stopMenuItem?.isEnabled = true
        refreshControlBar()

        try? await Task.sleep(nanoseconds: 50_000_000)

        let excludedNumbers = [panel.windowNumber, bar.windowNumber]
        do {
            try await captureBackend.start(region: region, excludedWindowNumbers: excludedNumbers)
        } catch let captureErr as CaptureError where captureErr == .permissionDenied {
            await stopSession()
            showPermissionAlert(message: captureErr.localizedDescription)
        } catch {
            await stopSession()
            showAlert(
                title: L10n.alertCaptureFailedTitle,
                message: error.localizedDescription,
                style: .warning
            )
        }
    }

    private func stopSession() async {
        translationGeneration &+= 1
        translationTask?.cancel()
        translationTask = nil
        await captureBackend.stop()
        overlayPanel?.orderOut(nil)
        overlayPanel = nil
        controlBar?.orderOut(nil)
        controlBar = nil
        overlayHidden = false
        showingOriginal = false
        lastOcrSnapshot = nil
        lastRenderState = nil
        stopMenuItem?.isEnabled = false
    }

    private func togglePause() {
        let next = !captureBackend.isPaused()
        captureBackend.setPaused(next)
        refreshControlBar()
    }

    private func toggleOverlayVisibility() {
        overlayHidden.toggle()
        if overlayHidden {
            overlayPanel?.orderOut(nil)
        } else {
            overlayPanel?.orderFrontRegardless()
        }
        refreshControlBar()
    }

    private func toggleOriginal() {
        showingOriginal.toggle()
        overlayPanel?.setShowOriginal(showingOriginal)
        refreshControlBar()
    }

    private func changeOrientation(_ orientation: TextOrientation) {
        let updated = SettingsStore.shared.update { $0.orientation = orientation }
        currentEngineStatus = L10n.statusRereading
        refreshControlBar()
        captureBackend.updateOcrConfig(
            sourceLanguage: updated.sourceLanguage,
            orientation: updated.orientation,
            enableInpaint: updated.naturalBackground
        )
    }

    private func changeSourceLanguage(_ source: SourceLanguage) {
        let updated = SettingsStore.shared.update { $0.sourceLanguage = source }
        currentEngineStatus = L10n.statusRereading
        refreshControlBar()
        captureBackend.updateOcrConfig(
            sourceLanguage: updated.sourceLanguage,
            orientation: updated.orientation,
            enableInpaint: updated.naturalBackground
        )
    }

    private func changeNaturalBackground(_ enabled: Bool) {
        let updated = SettingsStore.shared.update { $0.naturalBackground = enabled }
        captureBackend.updateOcrConfig(
            sourceLanguage: updated.sourceLanguage,
            orientation: updated.orientation,
            enableInpaint: updated.naturalBackground
        )
    }

    private func changeProvider(_ provider: TranslationProviderKind) {
        _ = SettingsStore.shared.update { $0.provider = provider }
        if let snapshot = lastOcrSnapshot, !snapshot.blocks.isEmpty {
            triggerTranslation(for: snapshot)
        }
    }

    private func changeTargetLanguage(_ lang: TargetLanguage) {
        _ = SettingsStore.shared.update { $0.targetLanguage = lang }
        if let snapshot = lastOcrSnapshot, !snapshot.blocks.isEmpty {
            triggerTranslation(for: snapshot)
        }
    }

    private func refreshControlBar() {
        controlBar?.updateState(
            paused: captureBackend.isPaused(),
            overlayHidden: overlayHidden,
            showingOriginal: showingOriginal,
            engineStatus: currentEngineStatus
        )
    }

    @objc private func quitAction() {
        NSApp.terminate(nil)
    }

    private func showPermissionAlert(message: String) {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = L10n.alertPermissionTitle
        alert.informativeText = message
        alert.addButton(withTitle: L10n.alertOpenSettings)
        alert.addButton(withTitle: L10n.alertCancel)
        NSApp.activate(ignoringOtherApps: true)
        if alert.runModal() == .alertFirstButtonReturn,
           let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture") {
            NSWorkspace.shared.open(url)
        }
    }

    private func showAlert(title: String, message: String, style: NSAlert.Style) {
        let alert = NSAlert()
        alert.alertStyle = style
        alert.messageText = title
        alert.informativeText = message
        NSApp.activate(ignoringOtherApps: true)
        alert.runModal()
    }
}
