//! Visual tokens, multi-theme palette definitions, typography scale, and Windows
//! DirectWrite font resolution for TridentRGB Lite.

use std::borrow::Cow;
use std::path::Path;

use gpui::{px, rgb, rgba, App, FontWeight, Hsla, Pixels, SharedString};

use crate::config::UiTheme;

/// Supported Windows Chinese font presets shown in the UI font selector.
pub const FONT_CANDIDATES: &[(&str, &str, &str, FontWeight)] = &[
    ("微软雅黑", "Microsoft YaHei", r"C:\Windows\Fonts\msyh.ttc", FontWeight::NORMAL),
    (
        "微软雅黑粗体",
        "Microsoft YaHei",
        r"C:\Windows\Fonts\msyhbd.ttc",
        FontWeight::BOLD,
    ),
    ("等线", "DengXian", r"C:\Windows\Fonts\Deng.ttf", FontWeight::NORMAL),
    ("黑体", "SimHei", r"C:\Windows\Fonts\simhei.ttf", FontWeight::NORMAL),
    ("楷体", "KaiTi", r"C:\Windows\Fonts\simkai.ttf", FontWeight::NORMAL),
    ("宋体", "SimSun", r"C:\Windows\Fonts\simsun.ttc", FontWeight::NORMAL),
    (
        "思源黑体",
        "Noto Sans SC",
        r"C:\Windows\Fonts\Noto Sans SC (TrueType).otf",
        FontWeight::NORMAL,
    ),
];

/// Complete color palette for a UI theme preset.
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg_titlebar: Hsla,
    pub bg_surface: Hsla,
    pub bg_elevated: Hsla,
    pub bg_inset: Hsla,
    pub bg_control: Hsla,
    pub bg_control_hover: Hsla,
    pub hairline: Hsla,
    pub hairline_strong: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub accent_border: Hsla,
    pub accent_on: Hsla,
    pub secondary_accent: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub ram_metal_top: Hsla,
    pub ram_metal_bottom: Hsla,
    pub led_off_rgb: [u8; 3],
    pub led_selection_border: Hsla,
    pub led_unselected_border: Hsla,
    pub shadow_tint: Hsla,
    pub scrollbar_track: Hsla,
}

impl Palette {
    /// Returns the color palette for the requested [`UiTheme`].
    pub fn for_theme(theme: UiTheme) -> Self {
        match theme {
            UiTheme::Obsidian => Self {
                bg_titlebar: rgb(0x08090C).into(),
                bg_surface: rgb(0x111318).into(),
                bg_elevated: rgb(0x181B22).into(),
                bg_inset: rgb(0x0D0F13).into(),
                bg_control: rgb(0x1C2029).into(),
                bg_control_hover: rgb(0x252A36).into(),
                hairline: rgb(0x212530).into(),
                hairline_strong: rgb(0x323847).into(),
                text_primary: rgb(0xF1F4F9).into(),
                text_secondary: rgb(0x9AA3B5).into(),
                text_muted: rgb(0x636C7E).into(),
                accent: rgb(0x38BDF8).into(),
                accent_soft: rgba(0x38BDF822).into(),
                accent_border: rgba(0x38BDF878).into(),
                accent_on: rgb(0x061018).into(),
                secondary_accent: rgb(0xA78BFA).into(),
                danger: rgb(0xF43F5E).into(),
                danger_soft: rgba(0xF43F5E24).into(),
                ok: rgb(0x22C55E).into(),
                warn: rgb(0xF59E0B).into(),
                ram_metal_top: rgb(0x21252E).into(),
                ram_metal_bottom: rgb(0x13161C).into(),
                led_off_rgb: [22, 25, 33],
                led_selection_border: rgb(0xFFFFFF).into(),
                led_unselected_border: rgba(0xFFFFFF20).into(),
                shadow_tint: rgba(0x000000BE).into(),
                scrollbar_track: rgba(0xFFFFFF0A).into(),
            },
            UiTheme::FrostLight => Self {
                bg_titlebar: rgb(0xE9EDF3).into(),
                bg_surface: rgb(0xF4F6FA).into(),
                bg_elevated: rgb(0xFFFFFF).into(),
                bg_inset: rgb(0xE6EBF2).into(),
                bg_control: rgb(0xEBEEF4).into(),
                bg_control_hover: rgb(0xDDE3EC).into(),
                hairline: rgb(0xD4DCE8).into(),
                hairline_strong: rgb(0xB6C2D4).into(),
                text_primary: rgb(0x111827).into(),
                text_secondary: rgb(0x4B5565).into(),
                text_muted: rgb(0x7B8698).into(),
                accent: rgb(0x0284C7).into(),
                accent_soft: rgba(0x0284C71F).into(),
                accent_border: rgba(0x0284C770).into(),
                accent_on: rgb(0xFFFFFF).into(),
                secondary_accent: rgb(0x7C3AED).into(),
                danger: rgb(0xE11D48).into(),
                danger_soft: rgba(0xE11D481A).into(),
                ok: rgb(0x16A34A).into(),
                warn: rgb(0xD97706).into(),
                ram_metal_top: rgb(0xE8EDF4).into(),
                ram_metal_bottom: rgb(0xD4DCE8).into(),
                led_off_rgb: [196, 204, 218],
                led_selection_border: rgb(0x0F172A).into(),
                led_unselected_border: rgba(0x0F172A2E).into(),
                shadow_tint: rgba(0x0F172A33).into(),
                scrollbar_track: rgba(0x0F172A12).into(),
            },
            UiTheme::RogCrimson => Self {
                bg_titlebar: rgb(0x0A080A).into(),
                bg_surface: rgb(0x120F13).into(),
                bg_elevated: rgb(0x1A151B).into(),
                bg_inset: rgb(0x0E0B0F).into(),
                bg_control: rgb(0x211A22).into(),
                bg_control_hover: rgb(0x2D232E).into(),
                hairline: rgb(0x2B212C).into(),
                hairline_strong: rgb(0x433245).into(),
                text_primary: rgb(0xF7F1F3).into(),
                text_secondary: rgb(0xB8A5AE).into(),
                text_muted: rgb(0x7C6872).into(),
                accent: rgb(0xF43F5E).into(),
                accent_soft: rgba(0xF43F5E24).into(),
                accent_border: rgba(0xF43F5E85).into(),
                accent_on: rgb(0xFFFFFF).into(),
                secondary_accent: rgb(0xFB923C).into(),
                danger: rgb(0xFB7185).into(),
                danger_soft: rgba(0xFB718524).into(),
                ok: rgb(0x22C55E).into(),
                warn: rgb(0xFBBF24).into(),
                ram_metal_top: rgb(0x261D22).into(),
                ram_metal_bottom: rgb(0x151014).into(),
                led_off_rgb: [30, 22, 26],
                led_selection_border: rgb(0xFFFFFF).into(),
                led_unselected_border: rgba(0xFFFFFF22).into(),
                shadow_tint: rgba(0x000000C8).into(),
                scrollbar_track: rgba(0xFFFFFF0C).into(),
            },
        }
    }
}

/// Live theme palette, font size, and DirectWrite font family derived from user configuration.
#[derive(Clone)]
pub struct ThemeScale {
    pub palette: Palette,
    pub font_family: SharedString,
    pub font_weight: FontWeight,
    pub base_px: f32,
}

impl ThemeScale {
    /// Builds a typography scale and palette for the requested theme, font preset, and size (`12..=22`).
    pub fn new(
        theme: UiTheme,
        font_name: &str,
        font_size: u8,
        available_system_fonts: &[String],
    ) -> Self {
        let base_px = f32::from(font_size.clamp(12, 22));
        let (family, weight) = resolve_dwrite_font(font_name, available_system_fonts);
        Self {
            palette: Palette::for_theme(theme),
            font_family: SharedString::from(family),
            font_weight: weight,
            base_px,
        }
    }

    pub fn heading(&self) -> Pixels {
        px((self.base_px + 0.5).min(22.5))
    }

    pub fn base(&self) -> Pixels {
        px(self.base_px)
    }

    pub fn sm(&self) -> Pixels {
        px((self.base_px - 2.0).max(11.0))
    }

    pub fn xs(&self) -> Pixels {
        px((self.base_px - 3.5).max(10.0))
    }
}

/// Discovers which Windows font presets exist on disk for the font selector menu.
pub fn discover_available_fonts() -> Vec<&'static str> {
    FONT_CANDIDATES
        .iter()
        .filter(|(_, _, path, _)| Path::new(path).is_file())
        .map(|(display_name, _, _, _)| *display_name)
        .collect()
}

/// Registers optional third-party fonts (e.g. Noto Sans SC) into GPUI's DirectWrite collection
/// if present on disk so selecting them renders cleanly without falling back.
pub fn preload_custom_fonts(cx: &App) {
    let noto_path = Path::new(r"C:\Windows\Fonts\Noto Sans SC (TrueType).otf");
    if noto_path.is_file() {
        if let Ok(bytes) = std::fs::read(noto_path) {
            let _ = cx.text_system().add_fonts(vec![Cow::Owned(bytes)]);
        }
    }
}

/// Maps a preset display name or custom installed font family name to a DirectWrite
/// font family and weight, falling back gracefully if missing.
pub fn resolve_dwrite_font(
    preferred_name: &str,
    system_fonts: &[String],
) -> (String, FontWeight) {
    let trimmed = preferred_name.trim();
    if let Some(&(display, dwrite_name, _, weight)) = FONT_CANDIDATES
        .iter()
        .find(|(display, _, _, _)| *display == trimmed)
    {
        if system_fonts.is_empty()
            || system_fonts.iter().any(|name| name.eq_ignore_ascii_case(dwrite_name))
        {
            return (dwrite_name.to_string(), weight);
        }
        if system_fonts.iter().any(|name| name == display) {
            return (display.to_string(), weight);
        }
    }

    if !trimmed.is_empty() {
        if let Some(matched) = system_fonts
            .iter()
            .find(|name| name.eq_ignore_ascii_case(trimmed))
        {
            return (matched.clone(), FontWeight::NORMAL);
        }
        if system_fonts.is_empty() {
            return (trimmed.to_string(), FontWeight::NORMAL);
        }
    }

    if system_fonts
        .iter()
        .any(|name| name.eq_ignore_ascii_case("Microsoft YaHei"))
    {
        return ("Microsoft YaHei".to_string(), FontWeight::NORMAL);
    }
    if system_fonts
        .iter()
        .any(|name| name.eq_ignore_ascii_case("Microsoft YaHei UI"))
    {
        return ("Microsoft YaHei UI".to_string(), FontWeight::NORMAL);
    }
    (".SystemUIFont".to_string(), FontWeight::NORMAL)
}

/// Returns up to `limit` installed system font families matching `query` case-insensitively.
pub fn search_system_fonts(query: &str, system_fonts: &[String], limit: usize) -> Vec<String> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut matches: Vec<String> = system_fonts
        .iter()
        .filter(|name| name.to_lowercase().contains(&needle))
        .cloned()
        .collect();
    matches.sort();
    matches.dedup();
    matches.truncate(limit);
    matches
}

/// Converts a 3-byte RGB tuple to GPUI `Hsla`.
pub fn rgb_to_hsla(c: [u8; 3]) -> Hsla {
    let hex = ((u32::from(c[0])) << 16) | ((u32::from(c[1])) << 8) | u32::from(c[2]);
    rgb(hex).into()
}

/// Converts a 3-byte RGB tuple with custom 0..=255 alpha to GPUI `Hsla`.
pub fn rgba_to_hsla(c: [u8; 3], alpha: u8) -> Hsla {
    let hex = ((u32::from(c[0])) << 24)
        | ((u32::from(c[1])) << 16)
        | ((u32::from(c[2])) << 8)
        | u32::from(alpha);
    rgba(hex).into()
}
