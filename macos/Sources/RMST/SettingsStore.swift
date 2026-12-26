import Foundation

enum SourceLanguage: String, CaseIterable, Sendable {
    case auto = "auto"
    case ja = "ja"
    case en = "en"
    case zhHans = "zh-Hans"
    case zhHant = "zh-Hant"
    case ko = "ko"

    var displayName: String {
        switch self {
        case .auto: return L10n.t("Auto Detect", "自动检测")
        case .ja: return L10n.t("Japanese", "日本語")
        case .en: return "English"
        case .zhHans: return L10n.t("Chinese (Simplified)", "简体中文")
        case .zhHant: return L10n.t("Chinese (Traditional)", "繁體中文")
        case .ko: return L10n.t("Korean", "한국어")
        }
    }

    var shortName: String {
        switch self {
        case .auto: return L10n.t("Auto", "自动")
        case .ja: return L10n.t("JA", "日文")
        case .en: return L10n.t("EN", "英文")
        case .zhHans: return L10n.t("ZH-S", "简中")
        case .zhHant: return L10n.t("ZH-T", "繁中")
        case .ko: return L10n.t("KO", "韩文")
        }
    }

    var visionLanguages: [String]? {
        switch self {
        case .auto: return nil
        case .ja: return ["ja-JP"]
        case .en: return ["en-US"]
        case .zhHans: return ["zh-Hans"]
        case .zhHant: return ["zh-Hant"]
        case .ko: return ["ko-KR"]
        }
    }
}

enum TextOrientation: String, CaseIterable, Sendable {
    case horizontal = "horizontal"
    case vertical = "vertical"

    var displayName: String {
        switch self {
        case .horizontal: return L10n.t("Horizontal", "横排")
        case .vertical: return L10n.t("Vertical (Manga)", "竖排 (日漫)")
        }
    }

    var shortName: String {
        switch self {
        case .horizontal: return L10n.t("Horiz", "横排")
        case .vertical: return L10n.t("Vert", "竖排")
        }
    }

    var isVertical: Bool {
        self == .vertical
    }
}

enum TargetLanguage: String, CaseIterable, Sendable {
    case zhHans = "zh-Hans"
    case zhHant = "zh-Hant"
    case en = "en"
    case ja = "ja"
    case ko = "ko"

    var displayName: String {
        switch self {
        case .zhHans: return L10n.t("Chinese (Simplified)", "简体中文")
        case .zhHant: return L10n.t("Chinese (Traditional)", "繁體中文")
        case .en: return "English"
        case .ja: return L10n.t("Japanese", "日本語")
        case .ko: return L10n.t("Korean", "한국어")
        }
    }

    var shortName: String {
        switch self {
        case .zhHans: return L10n.t("ZH-S", "简中")
        case .zhHant: return L10n.t("ZH-T", "繁中")
        case .en: return "EN"
        case .ja: return L10n.t("JA", "日文")
        case .ko: return L10n.t("KO", "韩文")
        }
    }

    var googleCode: String {
        switch self {
        case .zhHans: return "zh-CN"
        case .zhHant: return "zh-TW"
        case .en: return "en"
        case .ja: return "ja"
        case .ko: return "ko"
        }
    }

    var microsoftCode: String {
        switch self {
        case .zhHans: return "zh-Hans"
        case .zhHant: return "zh-Hant"
        case .en: return "en"
        case .ja: return "ja"
        case .ko: return "ko"
        }
    }
}

enum TranslationProviderKind: String, CaseIterable, Sendable {
    case microsoft = "microsoft"
    case google = "google"
    case openAi = "openai"

    var displayName: String {
        switch self {
        case .microsoft: return L10n.t("Microsoft Translate", "Microsoft 翻译")
        case .google: return L10n.t("Google Translate", "Google 翻译")
        case .openAi: return L10n.t("OpenAI Compatible", "OpenAI 兼容")
        }
    }

    var shortName: String {
        switch self {
        case .microsoft: return "Microsoft"
        case .google: return "Google"
        case .openAi: return "OpenAI"
        }
    }
}

struct OpenAIConfig: Sendable, Equatable {
    var baseURL: String
    var apiKey: String
    var model: String
    var systemPrompt: String

    static let defaultPrompt =
        "You are a professional screen translator for games, comics, and videos. Translate accurately, naturally, and concisely into the target language. Output ONLY the translated text without explanations."

    static let defaultConfig = OpenAIConfig(
        baseURL: "http://127.0.0.1:11434/v1",
        apiKey: "",
        model: "qwen2.5:7b",
        systemPrompt: defaultPrompt
    )
}

struct TranslationSettings: Sendable, Equatable {
    var appLanguage: AppLanguage
    var sourceLanguage: SourceLanguage
    var orientation: TextOrientation
    var targetLanguage: TargetLanguage
    var provider: TranslationProviderKind
    var naturalBackground: Bool
    var openAi: OpenAIConfig
}

final class SettingsStore: @unchecked Sendable {
    static let shared = SettingsStore()

    private let lock = NSLock()
    private let defaults = UserDefaults.standard

    private enum Keys {
        static let appLanguage = "rmst.appLanguage"
        static let sourceLanguage = "rmst.sourceLanguage"
        static let orientation = "rmst.orientation"
        static let targetLanguage = "rmst.targetLanguage"
        static let provider = "rmst.provider"
        static let naturalBackground = "rmst.naturalBackground"
        static let openAiBaseURL = "rmst.openai.baseURL"
        static let openAiApiKey = "rmst.openai.apiKey"
        static let openAiModel = "rmst.openai.model"
        static let openAiPrompt = "rmst.openai.prompt"
    }

    var current: TranslationSettings {
        lock.withLock { currentUnlocked() }
    }

    func update(_ mutate: (inout TranslationSettings) -> Void) -> TranslationSettings {
        lock.withLock {
            var next = currentUnlocked()
            mutate(&next)
            defaults.set(next.appLanguage.rawValue, forKey: Keys.appLanguage)
            defaults.set(next.sourceLanguage.rawValue, forKey: Keys.sourceLanguage)
            defaults.set(next.orientation.rawValue, forKey: Keys.orientation)
            defaults.set(next.targetLanguage.rawValue, forKey: Keys.targetLanguage)
            defaults.set(next.provider.rawValue, forKey: Keys.provider)
            defaults.set(next.naturalBackground, forKey: Keys.naturalBackground)
            defaults.set(next.openAi.baseURL, forKey: Keys.openAiBaseURL)
            defaults.set(next.openAi.apiKey, forKey: Keys.openAiApiKey)
            defaults.set(next.openAi.model, forKey: Keys.openAiModel)
            defaults.set(next.openAi.systemPrompt, forKey: Keys.openAiPrompt)
            return next
        }
    }

    private func currentUnlocked() -> TranslationSettings {
        let appLangRaw = defaults.string(forKey: Keys.appLanguage) ?? AppLanguage.en.rawValue
        let srcRaw = defaults.string(forKey: Keys.sourceLanguage) ?? SourceLanguage.auto.rawValue
        let oriRaw = defaults.string(forKey: Keys.orientation) ?? TextOrientation.horizontal.rawValue
        let langRaw = defaults.string(forKey: Keys.targetLanguage) ?? TargetLanguage.zhHans.rawValue
        let provRaw = defaults.string(forKey: Keys.provider) ?? TranslationProviderKind.microsoft.rawValue
        let naturalBg = defaults.object(forKey: Keys.naturalBackground) as? Bool ?? true
        let openAi = OpenAIConfig(
            baseURL: defaults.string(forKey: Keys.openAiBaseURL) ?? OpenAIConfig.defaultConfig.baseURL,
            apiKey: defaults.string(forKey: Keys.openAiApiKey) ?? "",
            model: defaults.string(forKey: Keys.openAiModel) ?? OpenAIConfig.defaultConfig.model,
            systemPrompt: defaults.string(forKey: Keys.openAiPrompt) ?? OpenAIConfig.defaultPrompt
        )
        return TranslationSettings(
            appLanguage: AppLanguage(rawValue: appLangRaw) ?? .en,
            sourceLanguage: SourceLanguage(rawValue: srcRaw) ?? .auto,
            orientation: TextOrientation(rawValue: oriRaw) ?? .horizontal,
            targetLanguage: TargetLanguage(rawValue: langRaw) ?? .zhHans,
            provider: TranslationProviderKind(rawValue: provRaw) ?? .microsoft,
            naturalBackground: naturalBg,
            openAi: openAi
        )
    }
}
