use crate::i18n::{self, AppLanguage};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceLanguage {
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "en")]
    En,
    #[serde(rename = "zh-Hans")]
    ZhHans,
    #[serde(rename = "zh-Hant")]
    ZhHant,
    #[serde(rename = "ko")]
    Ko,
}

impl SourceLanguage {
    pub const ALL: [SourceLanguage; 6] = [
        SourceLanguage::Auto,
        SourceLanguage::Ja,
        SourceLanguage::En,
        SourceLanguage::ZhHans,
        SourceLanguage::ZhHant,
        SourceLanguage::Ko,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Auto => i18n::t("Auto Detect", "自动检测"),
            Self::Ja => i18n::t("Japanese", "日本語"),
            Self::En => "English",
            Self::ZhHans => i18n::t("Chinese (Simplified)", "简体中文"),
            Self::ZhHant => i18n::t("Chinese (Traditional)", "繁體中文"),
            Self::Ko => i18n::t("Korean", "한국어"),
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::Auto => i18n::t("Auto", "自动"),
            Self::Ja => i18n::t("JA", "日文"),
            Self::En => i18n::t("EN", "英文"),
            Self::ZhHans => i18n::t("ZH-S", "简中"),
            Self::ZhHant => i18n::t("ZH-T", "繁中"),
            Self::Ko => i18n::t("KO", "韩文"),
        }
    }

    pub fn winrt_tag(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Ja => Some("ja"),
            Self::En => Some("en-US"),
            Self::ZhHans => Some("zh-Hans-CN"),
            Self::ZhHant => Some("zh-Hant-TW"),
            Self::Ko => Some("ko"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextOrientation {
    #[serde(rename = "horizontal")]
    Horizontal,
    #[serde(rename = "vertical")]
    Vertical,
}

impl TextOrientation {
    pub const ALL: [TextOrientation; 2] = [TextOrientation::Horizontal, TextOrientation::Vertical];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Horizontal => i18n::t("Horizontal", "横排"),
            Self::Vertical => i18n::t("Vertical (Manga)", "竖排 (日漫)"),
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::Horizontal => i18n::t("Horiz", "横排"),
            Self::Vertical => i18n::t("Vert", "竖排"),
        }
    }

    pub fn is_vertical(self) -> bool {
        self == Self::Vertical
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TargetLanguage {
    #[serde(rename = "zh-Hans")]
    ZhHans,
    #[serde(rename = "zh-Hant")]
    ZhHant,
    #[serde(rename = "en")]
    En,
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "ko")]
    Ko,
}

impl TargetLanguage {
    pub const ALL: [TargetLanguage; 5] = [
        TargetLanguage::ZhHans,
        TargetLanguage::ZhHant,
        TargetLanguage::En,
        TargetLanguage::Ja,
        TargetLanguage::Ko,
    ];

    pub fn raw_code(self) -> &'static str {
        match self {
            Self::ZhHans => "zh-Hans",
            Self::ZhHant => "zh-Hant",
            Self::En => "en",
            Self::Ja => "ja",
            Self::Ko => "ko",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ZhHans => i18n::t("Chinese (Simplified)", "简体中文"),
            Self::ZhHant => i18n::t("Chinese (Traditional)", "繁體中文"),
            Self::En => "English",
            Self::Ja => i18n::t("Japanese", "日本語"),
            Self::Ko => i18n::t("Korean", "한국어"),
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::ZhHans => i18n::t("ZH-S", "简中"),
            Self::ZhHant => i18n::t("ZH-T", "繁中"),
            Self::En => "EN",
            Self::Ja => i18n::t("JA", "日文"),
            Self::Ko => i18n::t("KO", "韩文"),
        }
    }

    pub fn google_code(self) -> &'static str {
        match self {
            Self::ZhHans => "zh-CN",
            Self::ZhHant => "zh-TW",
            Self::En => "en",
            Self::Ja => "ja",
            Self::Ko => "ko",
        }
    }

    pub fn microsoft_code(self) -> &'static str {
        self.raw_code()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TranslationProviderKind {
    #[serde(rename = "microsoft")]
    Microsoft,
    #[serde(rename = "google")]
    Google,
    #[serde(rename = "openai")]
    OpenAi,
}

impl TranslationProviderKind {
    pub const ALL: [TranslationProviderKind; 3] = [
        TranslationProviderKind::Microsoft,
        TranslationProviderKind::Google,
        TranslationProviderKind::OpenAi,
    ];

    pub fn raw_code(self) -> &'static str {
        match self {
            Self::Microsoft => "microsoft",
            Self::Google => "google",
            Self::OpenAi => "openai",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Microsoft => i18n::t("Microsoft Translate", "Microsoft 翻译"),
            Self::Google => i18n::t("Google Translate", "Google 翻译"),
            Self::OpenAi => i18n::t("OpenAI Compatible", "OpenAI 兼容"),
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::Microsoft => "Microsoft",
            Self::Google => "Google",
            Self::OpenAi => "OpenAI",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenAiConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
}

impl OpenAiConfig {
    pub const DEFAULT_PROMPT: &'static str = "You are a professional screen translator for games, comics, and videos. Translate accurately, naturally, and concisely into the target language. Output ONLY the translated text without explanations.";

    pub fn ollama_preset() -> Self {
        Self {
            base_url: "http://127.0.0.1:11434/v1".to_string(),
            api_key: String::new(),
            model: "qwen2.5:7b".to_string(),
            system_prompt: Self::DEFAULT_PROMPT.to_string(),
        }
    }

    pub fn bilibili_preset() -> Self {
        Self {
            base_url: "https://index-translate.bilibili.com/v1".to_string(),
            api_key: String::new(),
            model: "Index-Translate-9B".to_string(),
            system_prompt: Self::DEFAULT_PROMPT.to_string(),
        }
    }
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self::ollama_preset()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationSettings {
    #[serde(default)]
    pub app_language: AppLanguage,
    #[serde(default = "default_source_language")]
    pub source_language: SourceLanguage,
    #[serde(default = "default_orientation")]
    pub orientation: TextOrientation,
    #[serde(default = "default_target_language")]
    pub target_language: TargetLanguage,
    #[serde(default = "default_provider")]
    pub provider: TranslationProviderKind,
    #[serde(default = "default_true")]
    pub natural_background: bool,
    #[serde(default)]
    pub open_ai: OpenAiConfig,
}

fn default_source_language() -> SourceLanguage {
    SourceLanguage::Auto
}
fn default_orientation() -> TextOrientation {
    TextOrientation::Horizontal
}
fn default_target_language() -> TargetLanguage {
    TargetLanguage::ZhHans
}
fn default_provider() -> TranslationProviderKind {
    TranslationProviderKind::Microsoft
}
fn default_true() -> bool {
    true
}

impl Default for TranslationSettings {
    fn default() -> Self {
        Self {
            app_language: AppLanguage::En,
            source_language: SourceLanguage::Auto,
            orientation: TextOrientation::Horizontal,
            target_language: TargetLanguage::ZhHans,
            provider: TranslationProviderKind::Microsoft,
            natural_background: true,
            open_ai: OpenAiConfig::default(),
        }
    }
}

#[derive(Clone)]
pub struct SettingsStore {
    inner: Arc<RwLock<TranslationSettings>>,
    path: PathBuf,
}

impl SettingsStore {
    pub fn load() -> Self {
        let path = Self::config_path();
        let settings = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<TranslationSettings>(&s).ok())
            .unwrap_or_default();
        i18n::set_language(settings.app_language);
        Self {
            inner: Arc::new(RwLock::new(settings)),
            path,
        }
    }

    pub fn current(&self) -> TranslationSettings {
        self.inner.read().unwrap().clone()
    }

    pub fn update<F: FnOnce(&mut TranslationSettings)>(&self, mutate: F) -> TranslationSettings {
        let next = {
            let mut guard = self.inner.write().unwrap();
            mutate(&mut guard);
            i18n::set_language(guard.app_language);
            guard.clone()
        };
        self.save(&next);
        next
    }

    fn save(&self, settings: &TranslationSettings) {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(settings) {
            let _ = fs::write(&self.path, json);
        }
    }

    fn config_path() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("RMST").join("settings.json");
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                return dir.join("settings.json");
            }
        }
        PathBuf::from("settings.json")
    }
}
