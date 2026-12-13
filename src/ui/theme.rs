//! Visual tokens, typography scale, and Windows DirectWrite font resolution
//! for the V3 Obsidian Hardware Studio GPUI interface of TridentRGB Lite.

use std::borrow::Cow;
use std::path::Path;

use gpui::{px, rgb, rgba, App, FontWeight, Hsla, Pixels, SharedString};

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

/// Anodized obsidian palette tokens with restrained cyan studio accents so
/// hardware lighting colors remain the visual centerpiece.
pub struct Palette;

impl Palette {
    pub fn bg_titlebar() -> Hsla {
        rgb(0x08090C).into()
    }
    pub fn bg_surface() -> Hsla {
        rgb(0x111318).into()
    }
    pub fn bg_elevated() -> Hsla {
        rgb(0x181B22).into()
    }
    pub fn bg_inset() -> Hsla {
        rgb(0x0D0F13).into()
    }
    pub fn bg_control() -> Hsla {
        rgb(0x1C2029).into()
    }
    pub fn bg_control_hover() -> Hsla {
        rgb(0x252A36).into()
    }
    pub fn hairline() -> Hsla {
        rgb(0x212530).into()
    }
    pub fn hairline_strong() -> Hsla {
        rgb(0x323847).into()
    }
    pub fn text_primary() -> Hsla {
        rgb(0xF1F4F9).into()
    }
    pub fn text_secondary() -> Hsla {
        rgb(0x9AA3B5).into()
    }
    pub fn text_muted() -> Hsla {
        rgb(0x636C7E).into()
    }
    pub fn accent() -> Hsla {
        rgb(0x38BDF8).into()
    }
    pub fn accent_soft() -> Hsla {
        rgba(0x38BDF822).into()
    }
    pub fn accent_border() -> Hsla {
        rgba(0x38BDF878).into()
    }
    pub fn purple_accent() -> Hsla {
        rgb(0xA78BFA).into()
    }
    pub fn danger() -> Hsla {
        rgb(0xF43F5E).into()
    }
    pub fn danger_soft() -> Hsla {
        rgba(0xF43F5E24).into()
    }
    pub fn ok() -> Hsla {
        rgb(0x22C55E).into()
    }
    pub fn warn() -> Hsla {
        rgb(0xF59E0B).into()
    }
    pub fn ram_metal_top() -> Hsla {
        rgb(0x21252E).into()
    }
    pub fn ram_metal_bottom() -> Hsla {
        rgb(0x13161C).into()
    }
}

/// Live font size and DirectWrite font family scale derived from user configuration.
#[derive(Clone)]
pub struct ThemeScale {
    pub font_family: SharedString,
    pub font_weight: FontWeight,
    pub base_px: f32,
}

impl ThemeScale {
    /// Builds a typography scale for the requested font preset and pixel size (`12..=22`).
    pub fn new(font_name: &str, font_size: u8, available_system_fonts: &[String]) -> Self {
        let base_px = f32::from(font_size.clamp(12, 22));
        let (family, weight) = resolve_dwrite_font(font_name, available_system_fonts);
        Self {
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
