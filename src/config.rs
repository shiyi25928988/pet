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
    pub version: u32,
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
    settings.version = 1;
    settings
}

pub fn load_settings() -> AppSettings {
    match fs::read(settings_path()) {
        Ok(bytes) => parse_settings(&bytes).unwrap_or_default(),
        Err(_) => AppSettings::default(),
    }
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
            version: 1,
        };
        let bytes = serde_json::to_vec(&settings).unwrap();
        assert_eq!(parse_settings(&bytes), Some(settings));
    }
}
