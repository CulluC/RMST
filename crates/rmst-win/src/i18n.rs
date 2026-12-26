use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppLanguage {
    #[serde(rename = "en")]
    En,
    #[serde(rename = "zh-Hans")]
    ZhHans,
}

impl Default for AppLanguage {
    fn default() -> Self {
        Self::En
    }
}

impl AppLanguage {
    pub const ALL: [AppLanguage; 2] = [AppLanguage::En, AppLanguage::ZhHans];

    pub fn display_name(self) -> &'static str {
        match self {
            AppLanguage::En => "English",
            AppLanguage::ZhHans => "简体中文",
        }
    }

    fn as_u8(self) -> u8 {
        match self {
            AppLanguage::En => 0,
            AppLanguage::ZhHans => 1,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => AppLanguage::ZhHans,
            _ => AppLanguage::En,
        }
    }
}

static CURRENT_LANG: AtomicU8 = AtomicU8::new(0);

pub fn set_language(lang: AppLanguage) {
    CURRENT_LANG.store(lang.as_u8(), Ordering::Relaxed);
}

pub fn current_language() -> AppLanguage {
    AppLanguage::from_u8(CURRENT_LANG.load(Ordering::Relaxed))
}

#[inline]
pub fn t(en: &'static str, zh: &'static str) -> &'static str {
    match current_language() {
        AppLanguage::En => en,
        AppLanguage::ZhHans => zh,
    }
}

pub fn menu_tooltip() -> &'static str {
    t("RMST Real-Time Screen Translator", "RMST 实时屏幕翻译")
}
pub fn menu_select_region() -> &'static str {
    t("Select Translation Region... (Ctrl+Alt+S)", "框选实时翻译区域... (Ctrl+Alt+S)")
}
pub fn menu_stop_session() -> &'static str {
    t("Stop Current Session", "停止当前会话")
}
pub fn menu_hotkey_hint() -> &'static str {
    t("Hotkeys: Ctrl+Alt+P Pause · H Hide · O Original", "快捷键: Ctrl+Alt+P 暂停 · H 隐藏 · O 原文")
}
pub fn menu_settings() -> &'static str {
    t("Settings...", "翻译引擎与语言设置...")
}
pub fn menu_quit() -> &'static str {
    t("Quit RMST", "退出 RMST")
}

pub fn framing_hint() -> &'static str {
    t(
        "Drag to select a translation region (ESC or right-click to cancel)",
        "拖拽框选实时翻译区域（按 ESC 或右键取消）",
    )
}

pub fn btn_blend() -> &'static str {
    t("Blend", "融合")
}
pub fn btn_original() -> &'static str {
    t("Orig", "原文")
}
pub fn btn_translated() -> &'static str {
    t("Trans", "译文")
}
pub fn btn_pause() -> &'static str {
    t("Pause", "暂停")
}
pub fn btn_resume() -> &'static str {
    t("Resume", "继续")
}
pub fn btn_hide() -> &'static str {
    t("Hide", "隐藏")
}
pub fn btn_show() -> &'static str {
    t("Show", "显示")
}
pub fn btn_settings() -> &'static str {
    t("Settings", "设置")
}
pub fn btn_stop() -> &'static str {
    t("Stop", "停止")
}

pub fn status_ready() -> &'static str {
    t("Ready", "就绪")
}
pub fn status_watching() -> &'static str {
    t("Watching", "监听中")
}
pub fn status_paused() -> &'static str {
    t("Paused", "已暂停")
}
pub fn status_no_text() -> &'static str {
    t("No text", "无文字")
}
pub fn status_translating() -> &'static str {
    t("Translating...", "翻译中...")
}
pub fn status_rereading() -> &'static str {
    t("Reading...", "重识别中...")
}
pub fn status_failed() -> &'static str {
    t("Failed", "翻译失败")
}
pub fn status_starting_overlay() -> &'static str {
    t("Starting real-time translation...", "正在启动实时翻译...")
}
pub fn label_cache() -> &'static str {
    t("Cache", "缓存")
}
pub fn label_backup() -> &'static str {
    t("Backup", "备用")
}

pub fn banner_error(msg: &str) -> String {
    format!("{}{}", t("Translation failed: ", "翻译失败："), msg)
}
pub fn manga_load_failed(msg: &str) -> String {
    format!("{}{}", t("Failed to load manga OCR models: ", "日漫模型加载失败："), msg)
}

pub fn settings_title() -> &'static str {
    t("RMST Settings", "RMST 翻译设置")
}
pub fn settings_app_language() -> &'static str {
    t("Interface Language:", "界面语言：")
}
pub fn settings_orientation() -> &'static str {
    t("Writing Direction:", "文字方向：")
}
pub fn settings_source_lang() -> &'static str {
    t("Source Language:", "源语言：")
}
pub fn settings_target_lang() -> &'static str {
    t("Target Language:", "目标语言：")
}
pub fn settings_provider() -> &'static str {
    t("Translation Engine:", "翻译引擎：")
}
pub fn settings_natural_bg() -> &'static str {
    t(
        "Enable natural background repair (Rust Inpainting + Feathering)",
        "开启自然背景修复（纯 Rust Inpainting + 边缘羽化融合）",
    )
}
pub fn settings_hotkey_hint() -> &'static str {
    t(
        "Global Hotkeys: Ctrl+Alt+S Select · Ctrl+Alt+P Pause · Ctrl+Alt+H Hide · Ctrl+Alt+O Original",
        "全局快捷键：Ctrl+Alt+S 框选 · Ctrl+Alt+P 暂停 · Ctrl+Alt+H 隐藏 · Ctrl+Alt+O 原文",
    )
}
pub fn settings_openai_header() -> &'static str {
    t("OpenAI-Compatible API", "OpenAI 兼容接口设置")
}
pub fn settings_preset_ollama() -> &'static str {
    t("Preset: Local Ollama", "预设: 本地 Ollama")
}
pub fn settings_preset_bilibili() -> &'static str {
    t("Preset: Bilibili 9B (Free)", "预设: Bilibili 9B(免Key)")
}
pub fn settings_base_url() -> &'static str {
    t("Base URL:", "Base URL：")
}
pub fn settings_api_key() -> &'static str {
    t("API Key:", "API Key：")
}
pub fn settings_model() -> &'static str {
    t("Model:", "Model：")
}
pub fn settings_prompt() -> &'static str {
    t("System Prompt:", "系统提示词 (System Prompt)：")
}
pub fn settings_test_btn() -> &'static str {
    t("Test Connection", "测试翻译连接")
}
pub fn settings_save_btn() -> &'static str {
    t("Save & Apply", "保存并应用")
}
pub fn settings_ollama_applied() -> &'static str {
    t(
        "Applied local Ollama preset (make sure `ollama serve` is running).",
        "已填入本地 Ollama 预设（请确保已启动 ollama serve）",
    )
}
pub fn settings_bilibili_applied() -> &'static str {
    t(
        "Applied Bilibili Index-Translate 9B preset.",
        "已填入 Bilibili Index-Translate 9B 预设",
    )
}
pub fn settings_saved(provider: &str, target: &str) -> String {
    format!("{}{} → {}", t("Saved: ", "已保存："), provider, target)
}
pub fn settings_testing(provider: &str) -> String {
    match current_language() {
        AppLanguage::En => format!("Testing {provider}..."),
        AppLanguage::ZhHans => format!("正在测试 {provider}..."),
    }
}
pub fn settings_test_failed(err: &str) -> String {
    format!("{}{}", t("Failed: ", "失败："), err)
}
pub fn settings_test_ok(engine: &str, ms: u64, text: &str) -> String {
    match current_language() {
        AppLanguage::En => format!("Success ({engine}, {ms}ms): {text}"),
        AppLanguage::ZhHans => format!("成功 ({engine}, {ms}ms)：{text}"),
    }
}
