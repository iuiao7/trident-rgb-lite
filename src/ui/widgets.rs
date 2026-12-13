//! Reusable GPUI UI primitives for TridentRGB Lite: custom sliders with
//! smooth window-wide dragging, switches, pills, status badges, and RAM / Aura
//! hardware visualizers.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, relative, size,
    BoxShadow, Bounds, Hsla, MouseButton, MouseDownEvent, Pixels, ScrollHandle, SharedString,
};

use super::theme::{rgb_to_hsla, rgba_to_hsla, Palette, ThemeScale};

/// Converts a mouse X coordinate relative to a slider track's bounds into a clamped `[0.0, 1.0]` fraction.
pub fn slider_fraction_from_x(bounds: Bounds<Pixels>, mouse_x: Pixels) -> f32 {
    if bounds.size.width <= px(0.0) {
        return 0.0;
    }
    ((mouse_x - bounds.left()) / bounds.size.width).clamp(0.0, 1.0)
}

/// Converts `[0.0, 1.0]` fraction into an integer value inside `min..=max` (rounded).
pub fn fraction_to_u8(fraction: f32, min: u8, max: u8) -> u8 {
    let span = f32::from(max.saturating_sub(min));
    let val = f32::from(min) + fraction.clamp(0.0, 1.0) * span;
    val.round().clamp(f32::from(min), f32::from(max)) as u8
}

/// Computes normalized `(thumb_top_fraction, thumb_height_fraction)` for a vertical scrollbar.
/// Returns `None` when the viewport has no vertical overflow (`max_offset_y <= 1.0`).
pub fn scrollbar_thumb_fractions(
    viewport_h: Pixels,
    max_offset_y: Pixels,
    scroll_y: Pixels,
) -> Option<(f32, f32)> {
    if viewport_h <= px(0.0) || max_offset_y <= px(1.0) {
        return None;
    }
    let total_h = viewport_h + max_offset_y;
    let height_frac = (viewport_h / total_h).clamp(0.12, 1.0);
    let scroll_frac = (scroll_y / max_offset_y).clamp(0.0, 1.0);
    let top_frac = scroll_frac * (1.0 - height_frac);
    Some((top_frac, height_frac))
}

/// Renders a live vertical scrollbar linked to a [`ScrollHandle`], supporting mouse dragging.
pub fn vertical_scrollbar(
    id: &'static str,
    scroll_handle: ScrollHandle,
    bounds_slot: Rc<Cell<Bounds<Pixels>>>,
    on_start_drag: impl Fn(&MouseDownEvent, Bounds<Pixels>, &mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let bounds_for_down = bounds_slot.clone();
    let handle_for_paint = scroll_handle;

    div()
        .id(id)
        .w(px(10.0))
        .h_full()
        .py(px(4.0))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            on_start_drag(ev, bounds_for_down.get(), window, cx);
        })
        .child(
            canvas(
                move |bounds, _, _| {
                    bounds_slot.set(bounds);
                },
                move |bounds, _, window, _| {
                    let viewport_h = handle_for_paint.bounds().size.height;
                    let max_y = handle_for_paint.max_offset().y;
                    let scroll_y = -handle_for_paint.offset().y;
                    let Some((top_frac, height_frac)) =
                        scrollbar_thumb_fractions(viewport_h, max_y, scroll_y)
                    else {
                        return;
                    };

                    // Subtle vertical track
                    window.paint_quad(fill(bounds, rgba_to_hsla([255, 255, 255], 12)));

                    let track_h = bounds.size.height;
                    let thumb_y = bounds.top() + track_h * top_frac;
                    let thumb_h = (track_h * height_frac).max(px(22.0));
                    let thumb_bounds = Bounds::new(
                        point(bounds.left() + px(2.0), thumb_y),
                        size((bounds.size.width - px(4.0)).max(px(4.0)), thumb_h),
                    );
                    window.paint_quad(
                        fill(thumb_bounds, Palette::border_strong()).corner_radii(px(3.0)),
                    );
                },
            )
            .size_full(),
        )
}

/// Renders a labeled toggle switch with pill track and sliding thumb.
pub fn toggle_switch(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    checked: bool,
    enabled: bool,
    scale: &ThemeScale,
    on_toggle: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let id_str: SharedString = id.into();
    let label_str: SharedString = label.into();
    let track_bg = if checked {
        Palette::accent()
    } else {
        Palette::bg_control()
    };
    let track_border = if checked {
        Palette::accent()
    } else {
        Palette::border_strong()
    };

    div()
        .id(id_str)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .when(enabled, |d| {
            d.cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    on_toggle(window, cx);
                })
        })
        .when(!enabled, |d| d.opacity(0.45))
        .child(
            div()
                .w(px(34.0))
                .h(px(18.0))
                .rounded_full()
                .bg(track_bg)
                .border_1()
                .border_color(track_border)
                .px(px(2.0))
                .flex()
                .items_center()
                .when(checked, |d| d.justify_end())
                .when(!checked, |d| d.justify_start())
                .child(div().w(px(12.0)).h(px(12.0)).rounded_full().bg(gpui::white())),
        )
        .child(
            div()
                .text_size(scale.sm())
                .text_color(if checked {
                    Palette::text_primary()
                } else {
                    Palette::text_secondary()
                })
                .child(label_str),
        )
}

/// Visual state options for [`pill_button`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PillTone {
    Normal,
    Selected,
    Primary,
    Danger,
    DangerActive,
}

/// Renders a rounded pill button with hover and active visual hierarchy.
pub fn pill_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    tone: PillTone,
    enabled: bool,
    text_size: Pixels,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let (bg, border, fg, hover_bg) = match tone {
        PillTone::Normal => (
            Palette::bg_control(),
            Palette::border_subtle(),
            Palette::text_secondary(),
            Palette::bg_control_hover(),
        ),
        PillTone::Selected => (
            Palette::accent_soft(),
            Palette::accent_border(),
            Palette::text_primary(),
            Palette::accent_soft(),
        ),
        PillTone::Primary => (
            Palette::accent(),
            Palette::accent(),
            gpui::rgb(0x071018).into(),
            gpui::rgb(0x52D3FF).into(),
        ),
        PillTone::Danger => (
            Palette::bg_control(),
            Palette::border_strong(),
            Palette::danger(),
            Palette::danger_soft(),
        ),
        PillTone::DangerActive => (
            Palette::danger_soft(),
            Palette::danger(),
            Palette::danger(),
            Palette::danger_soft(),
        ),
    };

    div()
        .id(id.into())
        .px(px(12.0))
        .py(px(5.0))
        .rounded(px(7.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(text_size)
        .text_color(fg)
        .when(matches!(tone, PillTone::Primary | PillTone::Selected | PillTone::DangerActive), |d| {
            d.font_weight(gpui::FontWeight::SEMIBOLD)
        })
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    on_click(window, cx);
                })
        })
        .when(!enabled, |d| d.opacity(0.42))
        .child(label.into())
}

/// Renders a live hardware connection indicator pill (`● status`).
pub fn status_badge(
    ok: bool,
    text: impl Into<SharedString>,
    scale: &ThemeScale,
) -> gpui::Div {
    let dot_color = if ok { Palette::ok() } else { Palette::warn() };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(9.0))
        .py(px(3.0))
        .rounded_full()
        .bg(Palette::bg_chip())
        .border_1()
        .border_color(Palette::border_subtle())
        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(dot_color))
        .child(
            div()
                .text_size(scale.xs())
                .text_color(Palette::text_secondary())
                .child(text.into()),
        )
}

/// Configuration for a uniform horizontal slider row.
pub struct SliderSpec<'a> {
    pub id: &'static str,
    pub label: &'a str,
    pub value_text: String,
    pub fraction: f32,
    pub fill_color: Hsla,
    pub track_gradient: Option<(Hsla, Hsla)>,
    pub enabled: bool,
    pub scale: &'a ThemeScale,
    pub bounds_slot: Rc<Cell<Bounds<Pixels>>>,
}

/// Renders a unified labeled slider whose track geometry is captured on prepaint
/// so window-level drag tracking works even if the pointer leaves the track.
pub fn slider_row(
    spec: SliderSpec<'_>,
    on_start_drag: impl Fn(&MouseDownEvent, Bounds<Pixels>, &mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    let fraction = spec.fraction.clamp(0.0, 1.0);
    let bounds_for_canvas = spec.bounds_slot.clone();
    let bounds_for_down = spec.bounds_slot;

    let fill_bg = match spec.track_gradient {
        Some((from, to)) => linear_gradient(
            90.0,
            linear_color_stop(from, 0.0),
            linear_color_stop(to, 1.0),
        ),
        None => spec.fill_color.into(),
    };

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .when(!spec.enabled, |d| d.opacity(0.42))
        .child(
            div()
                .w(px(78.0))
                .text_size(spec.scale.sm())
                .text_color(Palette::text_secondary())
                .child(spec.label.to_string()),
        )
        .child(
            div()
                .id(spec.id)
                .relative()
                .flex_1()
                .h(px(19.0))
                .flex()
                .items_center()
                .when(spec.enabled, |d| {
                    d.cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                            let bounds = bounds_for_down.get();
                            on_start_drag(ev, bounds, window, cx);
                        })
                })
                // Track bar background
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(8.0))
                        .rounded_full()
                        .bg(Palette::track_bg())
                        .border_1()
                        .border_color(Palette::border_subtle())
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction))
                                .rounded_full()
                                .bg(fill_bg),
                        ),
                )
                // Thumb knob
                .child(
                    div()
                        .absolute()
                        .left(relative(fraction))
                        .ml(px(-7.0))
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded_full()
                        .bg(gpui::white())
                        .border_2()
                        .border_color(spec.fill_color)
                        .shadow(vec![BoxShadow {
                            color: rgba_to_hsla([0, 0, 0], 140),
                            offset: point(px(0.0), px(1.0)),
                            blur_radius: px(4.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }]),
                )
                // Invisible geometry capture overlay
                .child(
                    canvas(
                        move |bounds, _, _| {
                            bounds_for_canvas.set(bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
        .child(
            div()
                .w(px(46.0))
                .text_size(spec.scale.sm())
                .text_color(Palette::text_primary())
                .child(spec.value_text),
        )
}

/// Renders an anodized Trident-style DDR5 module silhouette with interactive glowing LED segments.
pub fn ram_module_visual(
    colors: &[[u8; 3]],
    led_count: usize,
    selected_led: usize,
    sync_all_leds: bool,
    led_off: bool,
    scale: &ThemeScale,
    on_select_led: impl Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static + Clone,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(Palette::ram_metal(), 0.0),
            linear_color_stop(Palette::ram_metal_dark(), 1.0),
        ))
        .border_1()
        .border_color(Palette::border_strong())
        // Light diffuser bar containing 8 clickable LED cells
        .child(
            div()
                // Interactive LED diffuser bar
                .flex()
                .flex_row()
                .gap(px(5.0))
                .p(px(4.0))
                .rounded(px(7.0))
                .bg(Palette::track_bg())
                .border_1()
                .border_color(Palette::border_subtle())
                .children((0..led_count).map(|idx| {
                    let raw = colors.get(idx).copied().unwrap_or([0, 180, 255]);
                    let display = if led_off { [20, 24, 34] } else { raw };
                    let fill_hsla = rgb_to_hsla(display);
                    let glow_hsla = rgba_to_hsla(display, if led_off { 0 } else { 150 });
                    let is_selected = sync_all_leds || selected_led == idx;
                    let on_select = on_select_led.clone();

                    div()
                        .id(("ram-led", idx))
                        .flex_1()
                        .h(px(24.0))
                        .rounded(px(5.0))
                        .bg(fill_hsla)
                        .border_2()
                        .border_color(if is_selected {
                            gpui::white().into()
                        } else {
                            rgba_to_hsla([255, 255, 255], 38)
                        })
                        .when(!led_off, |d| {
                            d.shadow(vec![BoxShadow {
                                color: glow_hsla,
                                offset: point(px(0.0), px(0.0)),
                                blur_radius: px(10.0),
                                spread_radius: px(1.0),
                                inset: false,
                            }])
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            on_select(idx, window, cx);
                        })
                        .child(
                            div()
                                .text_size(scale.xs())
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(contrasting_text(display))
                                .child(format!("{}", idx + 1)),
                        )
                })),
        )
        // Brushed aluminum heatspreader detail line
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(4.0))
                .child(
                    div()
                        .text_size(scale.xs())
                        .text_color(Palette::text_muted())
                        .child("TRIDENT Z5 DDR5 · 8 区独立导光条"),
                )
                .child(
                    div()
                        .text_size(scale.xs())
                        .text_color(Palette::accent())
                        .child(if sync_all_leds {
                            "当前: 全部灯珠联动".to_string()
                        } else {
                            format!("当前选中: 第 {} 颗", selected_led + 1)
                        }),
                ),
        )
}

/// Renders the motherboard Aura Sync preview card when editing motherboard + ARGB headers.
pub fn mobo_aura_visual(color: [u8; 3], led_off: bool, scale: &ThemeScale) -> gpui::Div {
    let shown = if led_off { [20, 24, 34] } else { color };
    let glow = rgba_to_hsla(shown, if led_off { 0 } else { 145 });

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .p(px(12.0))
        .rounded(px(10.0))
        .bg(linear_gradient(
            135.0,
            linear_color_stop(Palette::ram_metal(), 0.0),
            linear_color_stop(Palette::ram_metal_dark(), 1.0),
        ))
        .border_1()
        .border_color(Palette::border_strong())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(scale.base())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(Palette::text_primary())
                        .child("ROG STRIX B850-G · AURA SYNC"),
                )
                .child(
                    div()
                        .text_size(scale.xs())
                        .text_color(Palette::text_secondary())
                        .child("统一设置主板板载灯区与机箱 5V ARGB 接口"),
                ),
        )
        .child(
            div()
                .w(px(64.0))
                .h(px(28.0))
                .rounded(px(6.0))
                .bg(rgb_to_hsla(shown))
                .border_1()
                .border_color(gpui::white())
                .when(!led_off, |d| {
                    d.shadow(vec![BoxShadow {
                        color: glow,
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(12.0),
                        spread_radius: px(1.0),
                        inset: false,
                    }])
                }),
        )
}

/// Picks black or white foreground text for crisp legibility on arbitrary RGB swatches.
pub fn contrasting_text(rgb_val: [u8; 3]) -> Hsla {
    let luma = 0.299 * f32::from(rgb_val[0])
        + 0.587 * f32::from(rgb_val[1])
        + 0.114 * f32::from(rgb_val[2]);
    if luma > 150.0 {
        gpui::rgb(0x0B0E14).into()
    } else {
        gpui::rgb(0xF5F8FF).into()
    }
}
