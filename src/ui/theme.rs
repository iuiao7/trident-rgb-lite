//! Visual tokens, typography scale, and Windows DirectWrite font resolution
//! for the GPUI interface of TridentRGB Lite.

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

/// Palette tokens for the dark anodized hardware utility aesthetic.
pub struct Palette;

impl Palette {
    pub fn bg_window() -> Hsla {
        rgb(0x0D1017).into()
    }
    pub fn bg_titlebar() -> Hsla {
        rgb(0x090C11).into()
    }
    pub fn bg_card() -> Hsla {
        rgb(0x131823).into()
    }
    pub fn bg_card_inner() -> Hsla {
        rgb(0x181F2D).into()
    }
    pub fn bg_control() -> Hsla {
        rgb(0x1D2638).into()
    }
    pub fn bg_control_hover() -> Hsla {
        rgb(0x253046).into()
    }
    pub fn bg_chip() -> Hsla {
        rgb(0x151B27).into()
    }
    pub fn border_subtle() -> Hsla {
        rgb(0x232C3E).into()
    }
    pub fn border_strong() -> Hsla {
        rgb(0x34435E).into()
    }
    pub fn text_primary() -> Hsla {
        rgb(0xEEF3FB).into()
    }
    pub fn text_secondary() -> Hsla {
        rgb(0x9BA9C4).into()
    }
    pub fn text_muted() -> Hsla {
        rgb(0x667694).into()
    }
    pub fn accent() -> Hsla {
        rgb(0x2DC8FF).into()
    }
    pub fn accent_soft() -> Hsla {
        rgba(0x2DC8FF28).into()
    }
    pub fn accent_border() -> Hsla {
        rgba(0x2DC8FF8C).into()
    }
    pub fn purple_accent() -> Hsla {
        rgb(0x9B6BFF).into()
    }
    pub fn danger() -> Hsla {
        rgb(0xFF5D6C).into()
    }
    pub fn danger_soft() -> Hsla {
        rgba(0xFF5D6C29).into()
    }
    pub fn ok() -> Hsla {
        rgb(0x3EE48B).into()
    }
    pub fn warn() -> Hsla {
        rgb(0xF5A623).into()
    }
    pub fn track_bg() -> Hsla {
        rgb(0x0C1018).into()
    }
    pub fn ram_metal() -> Hsla {
        rgb(0x1B202C).into()
    }
    pub fn ram_metal_dark() -> Hsla {
        rgb(0x11151E).into()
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
        px((self.base_px + 1.5).min(23.5))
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

/// Maps a Chinese preset display name to a DirectWrite font family and weight,
/// falling back gracefully if the OS reports localized names or omits a font.
pub fn resolve_dwrite_font(
    preferred_name: &str,
    system_fonts: &[String],
) -> (&'static str, FontWeight) {
    let entry = FONT_CANDIDATES
        .iter()
        .find(|(display, _, _, _)| *display == preferred_name)
        .copied()
        .unwrap_or(FONT_CANDIDATES[0]);

    let (display, dwrite_name, _, weight) = entry;
    if system_fonts.is_empty() {
        return (dwrite_name, weight);
    }

    if system_fonts.iter().any(|name| name.eq_ignore_ascii_case(dwrite_name)) {
        return (dwrite_name, weight);
    }
    if system_fonts.iter().any(|name| name == display) {
        return (display, weight);
    }
    if system_fonts
        .iter()
        .any(|name| name.eq_ignore_ascii_case("Microsoft YaHei UI"))
    {
        return ("Microsoft YaHei UI", weight);
    }
    (".SystemUIFont", weight)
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
