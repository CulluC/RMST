import Foundation

enum AppLanguage: String, CaseIterable, Sendable {
    case en = "en"
    case zhHans = "zh-Hans"

    var displayName: String {
        switch self {
        case .en: return "English"
        case .zhHans: return "简体中文"
        }
    }
}

/// Centralized UI localization (default: English; optional: Simplified Chinese).
enum L10n {
    static var lang: AppLanguage { SettingsStore.shared.current.appLanguage }

    static func t(_ en: String, _ zh: String, _ language: AppLanguage? = nil) -> String {
        switch language ?? lang {
        case .en: return en
        case .zhHans: return zh
        }
    }

    // MARK: - Menu Bar
    static var menuTooltip: String { t("RMST Real-Time Screen Translator", "RMST 实时屏幕翻译") }
    static var menuSelectRegion: String { t("Select Translation Region... (⌥⌘S)", "框选实时翻译区域... (⌥⌘S)") }
    static var menuStopSession: String { t("Stop Current Session", "停止当前会话") }
    static var menuHotkeyHint: String { t("Hotkeys: ⌥⌘P Pause · ⌥⌘H Hide · ⌥⌘O Original", "快捷键: ⌥⌘P暂停 · ⌥⌘H隐藏 · ⌥⌘O原文") }
    static var menuSettings: String { t("Settings...", "翻译引擎与语言设置...") }
    static var menuQuit: String { t("Quit RMST", "退出 RMST") }

    // MARK: - Framing Overlay
    static var framingHint: String {
        t("Drag to select a translation region (ESC or right-click to cancel)", "拖拽框选实时翻译区域（按 ESC 或右键取消）")
    }

    // MARK: - Floating Control Bar
    static var btnBlend: String { t("Blend", "融合") }
    static var btnOriginal: String { t("Orig", "原文") }
    static var btnTranslated: String { t("Trans", "译文") }
    static var btnPause: String { t("Pause", "暂停") }
    static var btnResume: String { t("Resume", "继续") }
    static var btnHide: String { t("Hide", "隐藏") }
    static var btnShow: String { t("Show", "显示") }
    static var btnSettings: String { t("Settings", "设置") }
    static var btnStop: String { t("Stop", "停止") }

    static var tipOrientation: String { t("Switch Horizontal / Vertical Manga OCR mode", "切换横排 / 竖排（日漫模型）识别模式") }
    static var tipSourceLang: String { t("Lock source language", "锁定源语言") }
    static var tipTargetLang: String { t("Select target language", "选择目标语言") }
    static var tipProvider: String { t("Select translation engine", "选择翻译引擎") }
    static var tipBlend: String { t("Toggle Rust natural background repair (Inpainting + Feathering)", "开启/关闭纯 Rust 自然背景修复（Inpainting + 边缘羽化）") }
    static var tipOriginal: String { t("Toggle Original / Translated text (⌥⌘O)", "原文/译文切换 (⌥⌘O)") }
    static var tipPause: String { t("Pause / Resume real-time translation (⌥⌘P)", "暂停/继续实时翻译 (⌥⌘P)") }
    static var tipHide: String { t("Hide / Show translation overlay (⌥⌘H)", "隐藏/显示译文层 (⌥⌘H)") }

    // MARK: - Live Statuses
    static var statusReady: String { t("Ready", "就绪") }
    static var statusWatching: String { t("Watching", "监听中") }
    static var statusPaused: String { t("Paused", "已暂停") }
    static var statusNoText: String { t("No text", "无文字") }
    static var statusTranslating: String { t("Translating...", "翻译中...") }
    static var statusRereading: String { t("Reading...", "重识别中...") }
    static var statusFailed: String { t("Failed", "翻译失败") }
    static var statusStartingOverlay: String { t("Starting real-time translation...", "正在启动实时翻译...") }
    static var labelCache: String { t("Cache", "缓存") }
    static var labelBackup: String { t("Backup", "备用") }

    static func bannerError(_ msg: String) -> String { t("Translation failed: \(msg)", "翻译失败：\(msg)") }
    static func captureInterrupted(_ msg: String) -> String { t("Capture interrupted: \(msg)", "捕获中断：\(msg)") }
    static func mangaLoadFailed(_ msg: String) -> String { t("Failed to load manga OCR models: \(msg)", "日漫模型加载失败：\(msg)") }

    // MARK: - Settings Window
    static var settingsTitle: String { t("RMST Settings", "RMST 翻译设置") }
    static var settingsAppLanguage: String { t("Interface Language:", "界面语言：") }
    static var settingsOrientation: String { t("Writing Direction:", "文字方向：") }
    static var settingsSourceLang: String { t("Source Language:", "源语言：") }
    static var settingsTargetLang: String { t("Target Language:", "目标语言：") }
    static var settingsProvider: String { t("Translation Engine:", "翻译引擎：") }
    static var settingsNaturalBg: String {
        t("Enable natural background repair (Rust Inpainting + Feathering)", "开启自然背景修复（纯 Rust Inpainting + 边缘羽化融合）")
    }
    static var settingsHotkeyHint: String {
        t("Global Hotkeys: ⌥⌘S Select · ⌥⌘P Pause/Resume · ⌥⌘H Hide/Show · ⌥⌘O Original/Translated",
          "全局快捷键：⌥⌘S 框选 · ⌥⌘P 暂停/继续 · ⌥⌘H 隐藏/显示 · ⌥⌘O 原文/译文")
    }
    static var settingsOpenAiHeader: String { t("OpenAI-Compatible API", "OpenAI 兼容接口设置") }
    static var settingsPresetOllama: String { t("Preset: Local Ollama", "预设: 本地 Ollama") }
    static var settingsPresetBilibili: String { t("Preset: Bilibili 9B (Free)", "预设: Bilibili 9B(免Key)") }
    static var settingsBaseURL: String { t("Base URL:", "Base URL：") }
    static var settingsApiKey: String { t("API Key:", "API Key：") }
    static var settingsApiKeyPlaceholder: String { t("Optional (e.g. Ollama / Bilibili)", "可留空（如 Ollama / Bilibili）") }
    static var settingsModel: String { t("Model:", "Model：") }
    static var settingsPrompt: String { t("System Prompt:", "系统提示词 (System Prompt)：") }
    static var settingsTestBtn: String { t("Test Connection", "测试翻译连接") }
    static var settingsSaveBtn: String { t("Save & Apply", "保存并应用") }
    static var settingsOllamaApplied: String { t("Applied local Ollama preset (make sure `ollama serve` is running).", "已填入本地 Ollama 预设（请确保已启动 ollama serve）") }
    static var settingsBilibiliApplied: String { t("Applied Bilibili Index-Translate 9B preset.", "已填入 Bilibili Index-Translate 9B 预设") }
    static func settingsSaved(_ provider: String, _ target: String) -> String {
        t("Saved: \(provider) → \(target)", "已保存：\(provider) → \(target)")
    }
    static func settingsTesting(_ provider: String) -> String {
        t("Testing \(provider)...", "正在测试 \(provider)...")
    }
    static func settingsTestFailed(_ err: String) -> String {
        t("Failed: \(err)", "失败：\(err)")
    }
    static func settingsTestOk(_ engine: String, _ ms: Int, _ text: String) -> String {
        t("Success (\(engine), \(ms)ms): \(text)", "成功 (\(engine), \(ms)ms)：\(text)")
    }

    // MARK: - Alerts & Errors
    static var alertPermissionTitle: String { t("Screen Recording Permission Required", "需要重新授予「屏幕录制」权限") }
    static var alertOpenSettings: String { t("Open System Settings", "打开系统设置") }
    static var alertCancel: String { t("Cancel", "取消") }
    static var alertCaptureFailedTitle: String { t("Unable to Start ScreenCaptureKit", "无法启动 ScreenCaptureKit 抓帧") }

    static var errPermissionDenied: String {
        t("Screen Recording permission was denied. If you just rebuilt RMST, remove the old RMST entry with \"-\" in System Settings → Privacy & Security → Screen & System Audio Recording, re-add it, and restart RMST (or run: tccutil reset ScreenCapture com.rmst.app).",
          "未获得「屏幕录制」权限。如果你刚重新编译了 RMST，请在「系统设置 → 隐私与安全性 → 屏幕与系统音频录制」中先选中旧的 RMST 点左下角「-」删除，再重新添加并重启 RMST（或在终端执行 tccutil reset ScreenCapture com.rmst.app）。")
    }
    static func errDisplayNotFound(_ id: UInt32) -> String {
        t("Target display not found (displayID=\(id)).", "未找到目标显示器 (displayID=\(id))。")
    }
    static var errNoFrameYet: String { t("No frame captured yet. Please try again.", "尚未捕获到有效画面帧，请稍后再试。") }
    static func errInvalidEndpoint(_ url: String) -> String { t("Invalid translation endpoint: \(url)", "无效的翻译接口地址：\(url)") }
    static func errMalformedResponse(_ msg: String) -> String { t("Failed to parse translation response: \(msg)", "翻译结果解析失败：\(msg)") }
}
