use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::PathBuf;

pub const APP_DIR: &str = "DesktopPetAssistant";
pub const SETTINGS_FILE: &str = "settings.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppSettings {
    pub pet_type: String,
    pub pet_name: String,
    pub window_size: u32,
    pub transparency: u8,
    pub always_on_top: bool,
    pub auto_start: bool,
    pub position: (i32, i32),
    #[serde(default)]
    pub persona_id: String,
    pub version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AiConfig {
    pub api_url: String,
    pub model: String,
    pub temperature: f32,
    pub max_tokens: u32,
    pub timeout_ms: u64,
    pub enabled: bool,
}

/// 记忆档位（评审 P1-1 / P2）：原 `memoryEnabled: bool` 无法表达三档语义。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryMode {
    /// 不发送历史上下文、不落库，仅当前轮在内存。
    Off,
    /// 会话内存档，跨会话不复用（MVP 默认）。
    #[default]
    Session,
    /// 长期偏好记忆，跨会话复用。**尚未实现**，当前按 `Session` 工作。
    CrossSession,
}

impl MemoryMode {
    /// 界面展示名（AI 设置窗口的记忆档位下拉项）。
    pub fn label(self) -> &'static str {
        match self {
            MemoryMode::Off => "关闭（不保存对话）",
            MemoryMode::Session => "会话内",
            MemoryMode::CrossSession => "跨会话（尚未实现）",
        }
    }

    /// 跨会话档落地前，按会话内语义执行。
    pub fn effective(self) -> MemoryMode {
        match self {
            MemoryMode::CrossSession => MemoryMode::Session,
            other => other,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemorySettings {
    pub memory_mode: MemoryMode,
    /// 上下文保留的最近轮数（1 轮 = 1 条 user + 1 条 assistant）。
    pub max_context_rounds: u32,
    /// 上下文 token 上限，按 `ChatMessage.token_count` 从新到旧裁剪。
    pub max_context_tokens: u32,
    /// 摘要机制开关。摘要属 `TODO.md` C5，尚未实现，字段仅占位。
    #[serde(default)]
    pub summary_enabled: bool,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            memory_mode: MemoryMode::Session,
            max_context_rounds: 12,
            max_context_tokens: 3_000,
            summary_enabled: false,
        }
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            pet_type: "cat".to_string(),
            pet_name: "小咪".to_string(),
            window_size: 220,
            transparency: 100,
            always_on_top: true,
            auto_start: false,
            position: (120, 120),
            persona_id: "auto".to_string(),
            version: 1,
        }
    }
}

pub fn config_dir() -> PathBuf {
    match env::var_os("APPDATA") {
        Some(value) if !value.is_empty() => PathBuf::from(value).join(APP_DIR),
        _ => env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(APP_DIR),
    }
}

pub fn settings_path() -> PathBuf {
    config_dir().join(SETTINGS_FILE)
}

pub fn parse_settings(bytes: &[u8]) -> Option<AppSettings> {
    serde_json::from_slice::<AppSettings>(bytes)
        .ok()
        .map(sanitize)
}

pub fn sanitize(mut settings: AppSettings) -> AppSettings {
    if settings.pet_type != "cat" && settings.pet_type != "dog" {
        settings.pet_type = "cat".to_string();
    }
    let name = settings.pet_name.trim();
    settings.pet_name = if name.is_empty() {
        "小咪".to_string()
    } else {
        name.chars().take(24).collect()
    };
    settings.window_size = settings.window_size.clamp(140, 420);
    settings.transparency = settings.transparency.clamp(20, 100);
    let persona = settings.persona_id.trim();
    settings.persona_id = if persona.is_empty() {
        "auto".to_string()
    } else {
        persona.chars().take(32).collect()
    };
    settings.version = 1;
    settings
}

pub fn load_settings() -> AppSettings {
    match fs::read(settings_path()) {
        Ok(bytes) => parse_settings(&bytes).unwrap_or_default(),
        Err(_) => AppSettings::default(),
    }
}

pub fn ai_config_path() -> PathBuf {
    config_dir().join("ai_config.json")
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            api_url: String::new(),
            model: String::new(),
            temperature: 0.7,
            max_tokens: 512,
            timeout_ms: 20_000,
            enabled: false,
        }
    }
}

pub fn sanitize_ai_config(config: AiConfig) -> AiConfig {
    AiConfig {
        api_url: config.api_url.trim().trim_end_matches('/').to_string(),
        model: config.model.trim().to_string(),
        temperature: config.temperature.clamp(0.0, 2.0),
        max_tokens: config.max_tokens.clamp(64, 8192),
        timeout_ms: config.timeout_ms.clamp(1_000, 120_000),
        enabled: config.enabled,
    }
}

pub fn load_ai_config() -> AiConfig {
    match fs::read(ai_config_path()) {
        Ok(bytes) => serde_json::from_slice::<AiConfig>(&bytes)
            .map(sanitize_ai_config)
            .unwrap_or_default(),
        Err(_) => AiConfig::default(),
    }
}

pub fn save_ai_config(config: &AiConfig) -> std::io::Result<()> {
    let config = sanitize_ai_config(config.clone());
    let dir = config_dir();
    fs::create_dir_all(&dir)?;
    fs::write(ai_config_path(), serde_json::to_vec_pretty(&config).unwrap())
}

pub fn memory_settings_path() -> PathBuf {
    config_dir().join("memory_settings.json")
}

pub fn sanitize_memory_settings(mut settings: MemorySettings) -> MemorySettings {
    settings.max_context_rounds = settings.max_context_rounds.clamp(1, 50);
    settings.max_context_tokens = settings.max_context_tokens.clamp(500, 32_000);
    settings
}

pub fn load_memory_settings() -> MemorySettings {
    match fs::read(memory_settings_path()) {
        Ok(bytes) => serde_json::from_slice::<MemorySettings>(&bytes)
            .map(sanitize_memory_settings)
            .unwrap_or_default(),
        Err(_) => MemorySettings::default(),
    }
}

pub fn save_memory_settings(settings: &MemorySettings) -> std::io::Result<()> {
    let settings = sanitize_memory_settings(settings.clone());
    let dir = config_dir();
    fs::create_dir_all(&dir)?;
    fs::write(
        memory_settings_path(),
        serde_json::to_vec_pretty(&settings).unwrap(),
    )
}

pub fn save_settings(settings: &AppSettings) -> std::io::Result<()> {
    let settings = sanitize(settings.clone());
    let dir = config_dir();
    fs::create_dir_all(&dir)?;
    let target = settings_path();
    let temp = dir.join("settings.json.tmp");
    let backup = dir.join("settings.json.bak");
    fs::write(&temp, serde_json::to_vec_pretty(&settings).unwrap())?;
    if target.exists() {
        let _ = fs::remove_file(&backup);
        fs::rename(&target, &backup)?;
    }
    if let Err(error) = fs::rename(&temp, &target) {
        if backup.exists() {
            let _ = fs::rename(&backup, &target);
        }
        return Err(error);
    }
    let _ = fs::remove_file(&backup);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_valid() {
        let settings = sanitize(AppSettings::default());
        assert_eq!(settings.pet_type, "cat");
        assert_eq!(settings.transparency, 100);
        assert!(settings.window_size >= 140);
    }

    #[test]
    fn sanitize_repairs_invalid_values() {
        let settings = AppSettings {
            pet_type: "dragon".to_string(),
            pet_name: "   ".to_string(),
            window_size: 9999,
            transparency: 0,
            always_on_top: false,
            auto_start: false,
            position: (10, 20),
            persona_id: String::new(),
            version: 0,
        };
        let clean = sanitize(settings);
        assert_eq!(clean.pet_type, "cat");
        assert_eq!(clean.pet_name, "小咪");
        assert_eq!(clean.window_size, 420);
        assert_eq!(clean.transparency, 20);
        assert_eq!(clean.version, 1);
    }

    #[test]
    fn invalid_json_falls_back_to_default() {
        assert_eq!(parse_settings(b"not json"), None);
        assert_eq!(parse_settings(br#"{"pet_type":"dog"}"#), None);
    }

    #[test]
    fn round_trip_preserves_values() {
        let settings = AppSettings {
            pet_type: "dog".to_string(),
            pet_name: "旺财".to_string(),
            window_size: 260,
            transparency: 80,
            always_on_top: false,
            auto_start: true,
            position: (300, 400),
            persona_id: "humor".to_string(),
            version: 1,
        };
        let bytes = serde_json::to_vec(&settings).unwrap();
        assert_eq!(parse_settings(&bytes), Some(settings));
    }

    #[test]
    fn memory_mode_serialises_as_kebab_case() {
        let settings = MemorySettings {
            memory_mode: MemoryMode::CrossSession,
            max_context_rounds: 8,
            max_context_tokens: 2_000,
            summary_enabled: false,
        };
        let text = serde_json::to_string(&settings).unwrap();
        assert!(text.contains("\"cross-session\""));
        assert_eq!(
            serde_json::from_str::<MemorySettings>(&text).unwrap(),
            settings
        );
        assert_eq!(MemoryMode::default(), MemoryMode::Session);
        assert_eq!(MemoryMode::CrossSession.effective(), MemoryMode::Session);
    }

    #[test]
    fn memory_settings_are_clamped() {
        let settings = sanitize_memory_settings(MemorySettings {
            memory_mode: MemoryMode::Off,
            max_context_rounds: 0,
            max_context_tokens: 10,
            summary_enabled: true,
        });
        assert_eq!(settings.max_context_rounds, 1);
        assert_eq!(settings.max_context_tokens, 500);
        assert_eq!(settings.memory_mode, MemoryMode::Off);
    }
}
