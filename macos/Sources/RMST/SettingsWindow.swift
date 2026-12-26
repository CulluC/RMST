import AppKit

@MainActor
final class SettingsWindowController: NSWindowController {
    var onSettingsChanged: ((TranslationSettings) -> Void)?

    private let appLangLabel = NSTextField(labelWithString: "")
    private let orientationLabel = NSTextField(labelWithString: "")
    private let sourceLangLabel = NSTextField(labelWithString: "")
    private let targetLangLabel = NSTextField(labelWithString: "")
    private let providerLabel = NSTextField(labelWithString: "")
    private let hotkeyHintLabel = NSTextField(labelWithString: "")
    private let aiTitleLabel = NSTextField(labelWithString: "")
    private let baseURLLabel = NSTextField(labelWithString: "")
    private let apiKeyLabel = NSTextField(labelWithString: "")
    private let modelLabel = NSTextField(labelWithString: "")
    private let promptLabel = NSTextField(labelWithString: "")

    private let appLangPopup = NSPopUpButton()
    private let orientationPopup = NSPopUpButton()
    private let sourceLangPopup = NSPopUpButton()
    private let targetLangPopup = NSPopUpButton()
    private let providerPopup = NSPopUpButton()
    private let naturalBgCheckbox = NSButton(checkboxWithTitle: "", target: nil, action: nil)

    private let ollamaPresetBtn = NSButton(title: "", target: nil, action: nil)
    private let biliPresetBtn = NSButton(title: "", target: nil, action: nil)
    private let baseURLField = NSTextField()
    private let apiKeyField = NSSecureTextField()
    private let modelField = NSTextField()
    private let promptView = NSTextView()
    private let statusLabel = NSTextField(labelWithString: "")
    private let testBtn = NSButton(title: "", target: nil, action: nil)
    private let saveBtn = NSButton(title: "", target: nil, action: nil)

    private let translator: TranslatorService

    init(translator: TranslatorService) {
        self.translator = translator
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 520, height: 560),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        window.title = L10n.settingsTitle
        window.center()
        window.isReleasedWhenClosed = false
        super.init(window: window)
        setupUI()
        loadCurrentSettings()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    func showAndFocus() {
        loadCurrentSettings()
        window?.center()
        showWindow(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    private func setupUI() {
        guard let contentView = window?.contentView else { return }

        let root = NSStackView()
        root.orientation = .vertical
        root.alignment = .leading
        root.spacing = 10
        root.edgeInsets = NSEdgeInsets(top: 16, left: 20, bottom: 16, right: 20)
        root.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(root)
        NSLayoutConstraint.activate([
            root.leadingAnchor.constraint(equalTo: contentView.leadingAnchor),
            root.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
            root.topAnchor.constraint(equalTo: contentView.topAnchor),
            root.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
        ])

        for lang in AppLanguage.allCases {
            appLangPopup.addItem(withTitle: lang.displayName)
        }
        appLangPopup.target = self
        appLangPopup.action = #selector(appLanguagePicked)

        root.addArrangedSubview(makeRow(labelField: appLangLabel, control: appLangPopup))
        root.addArrangedSubview(makeRow(labelField: orientationLabel, control: orientationPopup))
        root.addArrangedSubview(makeRow(labelField: sourceLangLabel, control: sourceLangPopup))
        root.addArrangedSubview(makeRow(labelField: targetLangLabel, control: targetLangPopup))
        root.addArrangedSubview(makeRow(labelField: providerLabel, control: providerPopup))
        root.addArrangedSubview(naturalBgCheckbox)

        hotkeyHintLabel.font = NSFont.systemFont(ofSize: 11)
        hotkeyHintLabel.textColor = .secondaryLabelColor
        root.addArrangedSubview(hotkeyHintLabel)

        let divider = NSBox()
        divider.boxType = .separator
        divider.translatesAutoresizingMaskIntoConstraints = false
        root.addArrangedSubview(divider)
        divider.widthAnchor.constraint(equalTo: root.widthAnchor, constant: -40).isActive = true

        let headerRow = NSStackView()
        headerRow.orientation = .horizontal
        headerRow.spacing = 8
        aiTitleLabel.font = NSFont.systemFont(ofSize: 13, weight: .semibold)
        ollamaPresetBtn.target = self
        ollamaPresetBtn.action = #selector(applyOllamaPreset)
        ollamaPresetBtn.controlSize = .small
        biliPresetBtn.target = self
        biliPresetBtn.action = #selector(applyBilibiliPreset)
        biliPresetBtn.controlSize = .small
        headerRow.addArrangedSubview(aiTitleLabel)
        headerRow.addArrangedSubview(ollamaPresetBtn)
        headerRow.addArrangedSubview(biliPresetBtn)
        root.addArrangedSubview(headerRow)

        baseURLField.placeholderString = "http://127.0.0.1:11434/v1"
        modelField.placeholderString = "qwen2.5:7b / gpt-4o-mini"

        root.addArrangedSubview(makeRow(labelField: baseURLLabel, control: baseURLField))
        root.addArrangedSubview(makeRow(labelField: apiKeyLabel, control: apiKeyField))
        root.addArrangedSubview(makeRow(labelField: modelLabel, control: modelField))

        promptLabel.font = NSFont.systemFont(ofSize: 12)
        root.addArrangedSubview(promptLabel)

        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        scroll.translatesAutoresizingMaskIntoConstraints = false
        promptView.isEditable = true
        promptView.font = NSFont.systemFont(ofSize: 11.5)
        promptView.isVerticallyResizable = true
        promptView.autoresizingMask = [.width]
        scroll.documentView = promptView
        root.addArrangedSubview(scroll)
        NSLayoutConstraint.activate([
            scroll.widthAnchor.constraint(equalTo: root.widthAnchor, constant: -40),
            scroll.heightAnchor.constraint(equalToConstant: 74),
        ])

        statusLabel.font = NSFont.systemFont(ofSize: 11.5)
        statusLabel.textColor = .secondaryLabelColor
        root.addArrangedSubview(statusLabel)

        let actions = NSStackView()
        actions.orientation = .horizontal
        actions.spacing = 10
        testBtn.target = self
        testBtn.action = #selector(testConnectionAction)
        saveBtn.target = self
        saveBtn.action = #selector(saveAction)
        saveBtn.keyEquivalent = "\r"
        actions.addArrangedSubview(testBtn)
        actions.addArrangedSubview(saveBtn)
        root.addArrangedSubview(actions)
    }

    private func makeRow(labelField: NSTextField, control: NSView) -> NSStackView {
        labelField.alignment = .right
        labelField.translatesAutoresizingMaskIntoConstraints = false
        labelField.widthAnchor.constraint(equalToConstant: 132).isActive = true

        control.translatesAutoresizingMaskIntoConstraints = false
        control.widthAnchor.constraint(greaterThanOrEqualToConstant: 330).isActive = true

        let row = NSStackView(views: [labelField, control])
        row.orientation = .horizontal
        row.alignment = .centerY
        row.spacing = 8
        return row
    }

    private func applyLocalizedLabels(keeping settings: TranslationSettings) {
        window?.title = L10n.settingsTitle
        appLangLabel.stringValue = L10n.settingsAppLanguage
        orientationLabel.stringValue = L10n.settingsOrientation
        sourceLangLabel.stringValue = L10n.settingsSourceLang
        targetLangLabel.stringValue = L10n.settingsTargetLang
        providerLabel.stringValue = L10n.settingsProvider
        naturalBgCheckbox.title = L10n.settingsNaturalBg
        hotkeyHintLabel.stringValue = L10n.settingsHotkeyHint
        aiTitleLabel.stringValue = L10n.settingsOpenAiHeader
        ollamaPresetBtn.title = L10n.settingsPresetOllama
        biliPresetBtn.title = L10n.settingsPresetBilibili
        baseURLLabel.stringValue = L10n.settingsBaseURL
        apiKeyLabel.stringValue = L10n.settingsApiKey
        apiKeyField.placeholderString = L10n.settingsApiKeyPlaceholder
        modelLabel.stringValue = L10n.settingsModel
        promptLabel.stringValue = L10n.settingsPrompt
        testBtn.title = L10n.settingsTestBtn
        saveBtn.title = L10n.settingsSaveBtn

        orientationPopup.removeAllItems()
        for ori in TextOrientation.allCases { orientationPopup.addItem(withTitle: ori.displayName) }
        if let idx = TextOrientation.allCases.firstIndex(of: settings.orientation) { orientationPopup.selectItem(at: idx) }

        sourceLangPopup.removeAllItems()
        for src in SourceLanguage.allCases { sourceLangPopup.addItem(withTitle: src.displayName) }
        if let idx = SourceLanguage.allCases.firstIndex(of: settings.sourceLanguage) { sourceLangPopup.selectItem(at: idx) }

        targetLangPopup.removeAllItems()
        for lang in TargetLanguage.allCases { targetLangPopup.addItem(withTitle: lang.displayName) }
        if let idx = TargetLanguage.allCases.firstIndex(of: settings.targetLanguage) { targetLangPopup.selectItem(at: idx) }

        providerPopup.removeAllItems()
        for provider in TranslationProviderKind.allCases { providerPopup.addItem(withTitle: provider.displayName) }
        if let idx = TranslationProviderKind.allCases.firstIndex(of: settings.provider) { providerPopup.selectItem(at: idx) }
    }

    private func loadCurrentSettings() {
        let s = SettingsStore.shared.current
        if let idx = AppLanguage.allCases.firstIndex(of: s.appLanguage) {
            appLangPopup.selectItem(at: idx)
        }
        applyLocalizedLabels(keeping: s)
        naturalBgCheckbox.state = s.naturalBackground ? .on : .off
        baseURLField.stringValue = s.openAi.baseURL
        apiKeyField.stringValue = s.openAi.apiKey
        modelField.stringValue = s.openAi.model
        promptView.string = s.openAi.systemPrompt
        statusLabel.stringValue = ""
    }

    private func collectFormSettings() -> TranslationSettings {
        let appIdx = max(0, appLangPopup.indexOfSelectedItem)
        let oriIdx = max(0, orientationPopup.indexOfSelectedItem)
        let srcIdx = max(0, sourceLangPopup.indexOfSelectedItem)
        let provIdx = max(0, providerPopup.indexOfSelectedItem)
        let langIdx = max(0, targetLangPopup.indexOfSelectedItem)

        let appLanguage = AppLanguage.allCases[min(appIdx, AppLanguage.allCases.count - 1)]
        let orientation = TextOrientation.allCases[min(oriIdx, TextOrientation.allCases.count - 1)]
        let sourceLanguage = SourceLanguage.allCases[min(srcIdx, SourceLanguage.allCases.count - 1)]
        let provider = TranslationProviderKind.allCases[min(provIdx, TranslationProviderKind.allCases.count - 1)]
        let lang = TargetLanguage.allCases[min(langIdx, TargetLanguage.allCases.count - 1)]

        return TranslationSettings(
            appLanguage: appLanguage,
            sourceLanguage: sourceLanguage,
            orientation: orientation,
            targetLanguage: lang,
            provider: provider,
            naturalBackground: naturalBgCheckbox.state == .on,
            openAi: OpenAIConfig(
                baseURL: baseURLField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines),
                apiKey: apiKeyField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines),
                model: modelField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines),
                systemPrompt: promptView.string.trimmingCharacters(in: .whitespacesAndNewlines)
            )
        )
    }

    @objc private func appLanguagePicked() {
        let form = collectFormSettings()
        let saved = SettingsStore.shared.update { $0.appLanguage = form.appLanguage }
        applyLocalizedLabels(keeping: form)
        onSettingsChanged?(saved)
    }

    @objc private func applyOllamaPreset() {
        if let idx = TranslationProviderKind.allCases.firstIndex(of: .openAi) {
            providerPopup.selectItem(at: idx)
        }
        baseURLField.stringValue = "http://127.0.0.1:11434/v1"
        apiKeyField.stringValue = ""
        modelField.stringValue = "qwen2.5:7b"
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.stringValue = L10n.settingsOllamaApplied
    }

    @objc private func applyBilibiliPreset() {
        if let idx = TranslationProviderKind.allCases.firstIndex(of: .openAi) {
            providerPopup.selectItem(at: idx)
        }
        baseURLField.stringValue = "https://index-translate.bilibili.com/v1"
        apiKeyField.stringValue = ""
        modelField.stringValue = "Index-Translate-9B"
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.stringValue = L10n.settingsBilibiliApplied
    }

    @objc private func saveAction() {
        let form = collectFormSettings()
        let saved = SettingsStore.shared.update { $0 = form }
        applyLocalizedLabels(keeping: saved)
        onSettingsChanged?(saved)
        statusLabel.textColor = .systemGreen
        statusLabel.stringValue = L10n.settingsSaved(saved.provider.displayName, saved.targetLanguage.displayName)
    }

    @objc private func testConnectionAction() {
        let form = collectFormSettings()
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.stringValue = L10n.settingsTesting(form.provider.displayName)

        let sampleBlock = OcrTextBlockModel(
            text: "Hello, world! Ready for real-time screen translation.",
            rect: CGRect(x: 0, y: 0, width: 200, height: 24),
            lineCount: 1,
            glyphHeight: 20,
            confidence: 0.99,
            bgColor: RGBAColor(r: 255, g: 255, b: 255, a: 245),
            textColor: RGBAColor(r: 18, g: 20, b: 24, a: 255),
            repairedPlate: nil
        )

        Task {
            let result = await translator.translate(blocks: [sampleBlock], settings: form)
            if let err = result.errorMessage {
                statusLabel.textColor = .systemRed
                statusLabel.stringValue = L10n.settingsTestFailed(err)
            } else {
                let text = result.blocks.first?.translatedText ?? ""
                statusLabel.textColor = .systemGreen
                statusLabel.stringValue = L10n.settingsTestOk(result.engineLabel, result.elapsedMs, text)
            }
        }
    }
}
