//! Portable JSON configuration persistence (`config.json` beside the executable).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ene::registers::{EneDirection, EneMode};

pub const DEFAULT_LED_COUNT: usize = 8;
pub const PROFILE_COUNT: usize = 4;

/// Per-stick lighting configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StickConfig {
    pub mode: EneMode,
    pub colors: Vec<[u8; 3]>,
    pub sync_leds_to_first: bool,
    pub brightness: u8,
    /// Effect speed register value (`0` = fastest .. `4` = slowest).
    pub speed: u8,
    pub direction: EneDirection,
}

impl Default for StickConfig {
    fn default() -> Self {
        Self {
            mode: EneMode::Rainbow,
            colors: vec![[0, 180, 255]; DEFAULT_LED_COUNT],
            sync_leds_to_first: true,
            brightness: 100,
            speed: 2,
            direction: EneDirection::Forward,
        }
    }
}

fn default_true() -> bool {
    true
}

/// One of the 4 user preset slots (`配置 1` ~ `配置 4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileConfig {
    pub name: String,
    /// When `true`, `sticks[0]` controls all detected RAM sticks uniformly.
    pub sync_sticks: bool,
    /// When `true`, `sticks[0]` also drives motherboard & ARGB lighting.
    #[serde(default = "default_true")]
    pub sync_mobo: bool,
    pub sticks: Vec<StickConfig>,
    /// Independent motherboard & ARGB lighting parameters when `sync_mobo` is `false`.
    #[serde(default)]
    pub mobo: StickConfig,
}

impl Default for ProfileConfig {
    fn default() -> Self {
        Self {
            name: "配置".to_string(),
            sync_sticks: true,
            sync_mobo: true,
            sticks: vec![StickConfig::default(), StickConfig::default()],
            mobo: StickConfig::default(),
        }
    }
}

fn default_font_size() -> u8 {
    16
}

fn default_font_name() -> String {
    "微软雅黑".to_string()
}

/// Selectable appearance modes for the GPUI studio window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiTheme {
    #[default]
    System,
    #[serde(alias = "FrostLight")]
    Light,
    #[serde(alias = "Obsidian", alias = "RogCrimson")]
    Dark,
}

impl UiTheme {
    /// All selectable UI theme modes in display order.
    pub const ALL: &'static [UiTheme] = &[UiTheme::System, UiTheme::Light, UiTheme::Dark];

    /// Simplified Chinese label shown in the settings drawer and titlebar toggle.
    pub const fn label_zh(self) -> &'static str {
        match self {
            UiTheme::System => "跟随系统",
            UiTheme::Light => "浅色",
            UiTheme::Dark => "深色",
        }
    }

    /// Compact prefix symbol representing the theme mode in the titlebar pill.
    pub const fn icon_prefix(self) -> &'static str {
        match self {
            UiTheme::System => "◐",
            UiTheme::Light => "☀",
            UiTheme::Dark => "☾",
        }
    }

    /// Returns the next theme mode in cyclic order (`System -> Light -> Dark -> System`).
    pub const fn next(self) -> Self {
        match self {
            UiTheme::System => UiTheme::Light,
            UiTheme::Light => UiTheme::Dark,
            UiTheme::Dark => UiTheme::System,
        }
    }
}

/// Top-level portable configuration stored in `config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub active_profile: usize,
    pub led_off: bool,
    pub auto_start: bool,
    pub startup_exit_after_apply: bool,
    pub minimize_to_tray_on_close: bool,
    #[serde(default = "default_true")]
    pub sleep_led_off: bool,
    #[serde(default = "default_font_size")]
    pub font_size: u8,
    #[serde(default = "default_font_name")]
    pub font_name: String,
    #[serde(default)]
    pub theme: UiTheme,
    pub profiles: [ProfileConfig; PROFILE_COUNT],
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut profiles: [ProfileConfig; PROFILE_COUNT] = Default::default();
        for (idx, p) in profiles.iter_mut().enumerate() {
            p.name = format!("配置 {}", idx + 1);
        }
        Self {
            active_profile: 0,
            led_off: false,
            auto_start: false,
            startup_exit_after_apply: false,
            minimize_to_tray_on_close: true,
            sleep_led_off: true,
            font_size: default_font_size(),
            font_name: default_font_name(),
            theme: UiTheme::default(),
            profiles,
        }
    }
}

impl AppConfig {
    /// Resolves `config.json` in the executable's directory.
    pub fn default_path() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("config.json")))
            .unwrap_or_else(|| PathBuf::from("config.json"))
    }

    /// Loads configuration from `path`, falling back cleanly to defaults if missing or corrupt.
    pub fn load_or_default(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let mut cfg: AppConfig = serde_json::from_str(&raw).unwrap_or_default();
        cfg.normalize(2);
        cfg
    }

    /// Saves configuration atomically via a temporary file and rename.
    pub fn save_atomic(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut copy = self.clone();
        copy.normalize(2);
        let json = serde_json::to_string_pretty(&copy)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        // On Windows, `fs::rename` replaces existing destination on Rust 1.80+,
        // but removing first if needed keeps behavior deterministic across filesystems.
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        std::fs::rename(&tmp, path)
    }

    /// Clamps indices and ensures each profile has at least `min_sticks` stick entries.
    pub fn normalize(&mut self, min_sticks: usize) {
        let target_sticks = min_sticks.max(1);
        self.active_profile = self.active_profile.min(PROFILE_COUNT - 1);
        self.font_size = self.font_size.clamp(12, 22);
        if self.font_name.trim().is_empty() {
            self.font_name = default_font_name();
        }
        for (idx, profile) in self.profiles.iter_mut().enumerate() {
            if profile.name.trim().is_empty() {
                profile.name = format!("配置 {}", idx + 1);
            }
            while profile.sticks.len() < target_sticks {
                profile.sticks.push(StickConfig::default());
            }
            for stick in &mut profile.sticks {
                normalize_stick(stick);
            }
            normalize_stick(&mut profile.mobo);
        }
    }
}

fn normalize_stick(stick: &mut StickConfig) {
    stick.brightness = stick.brightness.min(100);
    stick.speed = stick.speed.min(4);
    if stick.colors.len() < DEFAULT_LED_COUNT {
        let fill = stick.colors.first().copied().unwrap_or([0, 180, 255]);
        stick.colors.resize(DEFAULT_LED_COUNT, fill);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_corrupt_json_falls_back_to_valid_default() {
        let dir = std::env::temp_dir().join("trident_rgb_lite_test_corrupt");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.json");
        std::fs::write(&path, "{ not valid json !!!").unwrap();

        let cfg = AppConfig::load_or_default(&path);
        assert_eq!(cfg.active_profile, 0);
        assert_eq!(cfg.profiles.len(), 4);
        assert_eq!(cfg.profiles[0].sticks.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_out_of_range_values_are_normalized() {
        let dir = std::env::temp_dir().join("trident_rgb_lite_test_norm");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.json");
        let mut raw = AppConfig::default();
        raw.active_profile = 99;
        raw.profiles[0].sticks[0].brightness = 250;
        raw.profiles[0].sticks[0].speed = 99;
        raw.profiles[0].sticks.truncate(0);
        std::fs::write(&path, serde_json::to_string(&raw).unwrap()).unwrap();

        let cfg = AppConfig::load_or_default(&path);
        assert_eq!(cfg.active_profile, 3);
        assert!(cfg.profiles[0].sticks.len() >= 2);
        assert!(cfg.profiles[0].sticks[0].brightness <= 100);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_save_atomic_round_trip_preserves_independent_sticks() {
        let dir = std::env::temp_dir().join("trident_rgb_lite_test_roundtrip");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.json");

        let mut cfg = AppConfig::default();
        cfg.profiles[1].sync_sticks = false;
        cfg.profiles[1].sticks[0].mode = EneMode::Static;
        cfg.profiles[1].sticks[0].colors[0] = [255, 0, 0];
        cfg.profiles[1].sticks[1].mode = EneMode::Breathing;
        cfg.profiles[1].sticks[1].colors[0] = [0, 255, 0];
        cfg.save_atomic(&path).unwrap();

        let loaded = AppConfig::load_or_default(&path);
        assert_eq!(loaded, cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_font_settings_default_and_clamp_range() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.font_size, 16);
        assert_eq!(cfg.font_name, "微软雅黑");

        cfg.font_size = 4;
        cfg.font_name = "   ".into();
        cfg.normalize(2);
        assert_eq!(cfg.font_size, 12);
        assert_eq!(cfg.font_name, "微软雅黑");

        cfg.font_size = 99;
        cfg.normalize(2);
        assert_eq!(cfg.font_size, 22);
    }
}
