//! Reusable GPUI UI primitives for the V3 Obsidian Hardware Studio:
//! sliders, switches, pills, scrollbars, and interactive hardware stage cards.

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
        .w(px(8.0))
        .h_full()
        .py(px(3.0))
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

                    window.paint_quad(fill(bounds, rgba_to_hsla([255, 255, 255], 10)));

                    let track_h = bounds.size.height;
                    let thumb_y = bounds.top() + track_h * top_frac;
                    let thumb_h = (track_h * height_frac).max(px(22.0));
                    let thumb_bounds = Bounds::new(
                        point(bounds.left() + px(1.5), thumb_y),
                        size((bounds.size.width - px(3.0)).max(px(4.0)), thumb_h),
                    );
                    window.paint_quad(
                        fill(thumb_bounds, Palette::hairline_strong()).corner_radii(px(3.0)),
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
        Palette::hairline_strong()
    };

    div()
        .id(id_str)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .when(enabled, |d| {
            d.cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    on_toggle(window, cx);
                })
        })
        .when(!enabled, |d| d.opacity(0.42))
        .child(
            div()
                .w(px(30.0))
                .h(px(16.0))
                .rounded_full()
                .bg(track_bg)
                .border_1()
                .border_color(track_border)
                .px(px(2.0))
                .flex()
                .items_center()
                .when(checked, |d| d.justify_end())
                .when(!checked, |d| d.justify_start())
                .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(gpui::white())),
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

/// Visual role variants for [`pill_button`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PillTone {
    Ghost,
    Normal,
    Selected,
    Primary,
    Danger,
    DangerActive,
}

/// Renders a crisp studio button with restrained obsidian styling.
pub fn pill_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    tone: PillTone,
    enabled: bool,
    text_size: Pixels,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let (bg, border, fg, hover_bg) = match tone {
        PillTone::Ghost => (
            gpui::transparent_black(),
            gpui::transparent_black(),
            Palette::text_secondary(),
            Palette::bg_control(),
        ),
        PillTone::Normal => (
            Palette::bg_control(),
            Palette::hairline(),
            Palette::text_secondary(),
            Palette::bg_control_hover(),
        ),
        PillTone::Selected => (
            Palette::bg_elevated(),
            Palette::accent_border(),
            Palette::text_primary(),
            Palette::bg_control_hover(),
        ),
        PillTone::Primary => (
            Palette::accent(),
            Palette::accent(),
            gpui::rgb(0x061018).into(),
            gpui::rgb(0x60CEFA).into(),
        ),
        PillTone::Danger => (
            Palette::bg_control(),
            Palette::hairline(),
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
        .px(px(11.0))
        .py(px(4.5))
        .rounded(px(6.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(text_size)
        .text_color(fg)
        .when(
            matches!(tone, PillTone::Primary | PillTone::Selected | PillTone::DangerActive),
            |d| d.font_weight(gpui::FontWeight::SEMIBOLD),
        )
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    on_click(window, cx);
                })
        })
        .when(!enabled, |d| d.opacity(0.4))
        .child(label.into())
}

/// Renders a compact hardware telemetry dot pill for the titlebar.
pub fn titlebar_telemetry_dot(ok: bool, label: &'static str, scale: &ThemeScale) -> gpui::Div {
    let dot_color = if ok { Palette::ok() } else { Palette::warn() };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .px(px(7.0))
        .py(px(2.0))
        .rounded_full()
        .bg(Palette::bg_inset())
        .border_1()
        .border_color(Palette::hairline())
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot_color))
        .child(
            div()
                .text_size(scale.xs())
                .text_color(Palette::text_secondary())
                .child(label),
        )
}

/// Renders an interactive hardware link bridge (`双条同步` / `同步主板`) placed between devices.
pub fn sync_link_bridge(
    id: &'static str,
    label: &'static str,
    linked: bool,
    scale: &ThemeScale,
    on_toggle: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .px(px(7.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .cursor_pointer()
        .bg(if linked {
            Palette::accent_soft()
        } else {
            Palette::bg_inset()
        })
        .border_1()
        .border_color(if linked {
            Palette::accent_border()
        } else {
            Palette::hairline()
        })
        .hover(|s| {
            s.bg(if linked {
                Palette::accent_soft()
            } else {
                Palette::bg_control_hover()
            })
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            on_toggle(window, cx);
        })
        .child(
            div()
                .text_size(scale.xs())
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(if linked {
                    Palette::accent()
                } else {
                    Palette::text_muted()
                })
                .child(if linked { "⇄ 已联动" } else { "⇄ 独立" }),
        )
        .child(
            div()
                .text_size(scale.xs())
                .text_color(if linked {
                    Palette::text_primary()
                } else {
                    Palette::text_secondary()
                })
                .child(label),
        )
}

/// Renders an interactive RAM module card on the top Hardware Stage.
pub fn stage_ram_card(
    id: &'static str,
    title: &'static str,
    subtitle: String,
    colors: &[[u8; 3]],
    led_count: usize,
    led_off: bool,
    selected: bool,
    dimmed: bool,
    scale: &ThemeScale,
    on_select: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(9.0))
        .rounded(px(8.0))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(Palette::ram_metal_top(), 0.0),
            linear_color_stop(Palette::ram_metal_bottom(), 1.0),
        ))
        .border_1()
        .border_color(if selected {
            Palette::accent()
        } else {
            Palette::hairline()
        })
        .when(selected, |d| {
            d.shadow(vec![BoxShadow {
                color: rgba_to_hsla([56, 189, 248], 45),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(10.0),
                spread_radius: px(0.0),
                inset: false,
            }])
        })
        .when(!dimmed, |d| {
            d.cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    on_select(window, cx);
                })
        })
        .when(dimmed, |d| d.opacity(0.68))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(scale.sm())
                        .font_weight(if selected {
                            gpui::FontWeight::SEMIBOLD
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .text_color(if selected {
                            Palette::text_primary()
                        } else {
                            Palette::text_secondary()
                        })
                        .child(title),
                )
                .child(
                    div()
                        .text_size(scale.xs())
                        .text_color(if selected {
                            Palette::accent()
                        } else {
                            Palette::text_muted()
                        })
                        .child(subtitle),
                ),
        )
        // Mini glowing LED diffuser strip
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(3.0))
                .p(px(3.0))
                .rounded(px(5.0))
                .bg(Palette::bg_inset())
                .children((0..led_count).map(|idx| {
                    let raw = colors.get(idx).copied().unwrap_or([0, 180, 255]);
                    let shown = if led_off { [22, 25, 33] } else { raw };
                    div()
                        .flex_1()
                        .h(px(14.0))
                        .rounded(px(2.5))
                        .bg(rgb_to_hsla(shown))
                        .when(!led_off, |d| {
                            d.shadow(vec![BoxShadow {
                                color: rgba_to_hsla(shown, 125),
                                offset: point(px(0.0), px(0.0)),
                                blur_radius: px(6.0),
                                spread_radius: px(0.0),
                                inset: false,
                            }])
                        })
                })),
        )
}

/// Renders the interactive Motherboard & ARGB card on the top Hardware Stage.
pub fn stage_mobo_card(
    subtitle: String,
    color: [u8; 3],
    led_off: bool,
    selected: bool,
    dimmed: bool,
    scale: &ThemeScale,
    on_select: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let shown = if led_off { [22, 25, 33] } else { color };

    div()
        .id("stage-mobo-card")
        .w(px(195.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(9.0))
        .rounded(px(8.0))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(Palette::ram_metal_top(), 0.0),
            linear_color_stop(Palette::ram_metal_bottom(), 1.0),
        ))
        .border_1()
        .border_color(if selected {
            Palette::accent()
        } else {
            Palette::hairline()
        })
        .when(selected, |d| {
            d.shadow(vec![BoxShadow {
                color: rgba_to_hsla([56, 189, 248], 45),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(10.0),
                spread_radius: px(0.0),
                inset: false,
            }])
        })
        .when(!dimmed, |d| {
            d.cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    on_select(window, cx);
                })
        })
        .when(dimmed, |d| d.opacity(0.68))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(scale.sm())
                        .font_weight(if selected {
                            gpui::FontWeight::SEMIBOLD
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .text_color(if selected {
                            Palette::text_primary()
                        } else {
                            Palette::text_secondary()
                        })
                        .child("主板 & ARGB"),
                )
                .child(
                    div()
                        .text_size(scale.xs())
                        .text_color(if selected {
                            Palette::accent()
                        } else {
                            Palette::text_muted()
                        })
                        .child(subtitle),
                ),
        )
        .child(
            div()
                .h(px(20.0))
                .rounded(px(5.0))
                .p(px(3.0))
                .bg(Palette::bg_inset())
                .child(
                    div()
                        .size_full()
                        .rounded(px(3.0))
                        .bg(rgb_to_hsla(shown))
                        .when(!led_off, |d| {
                            d.shadow(vec![BoxShadow {
                                color: rgba_to_hsla(shown, 125),
                                offset: point(px(0.0), px(0.0)),
                                blur_radius: px(7.0),
                                spread_radius: px(0.0),
                                inset: false,
                            }])
                        }),
                ),
        )
}

/// Renders the zoomed-in 8-LED clickable strip inside the Right Studio pane for fine per-LED editing.
pub fn zoomed_led_strip(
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
        .flex_row()
        .gap(px(5.0))
        .p(px(5.0))
        .rounded(px(7.0))
        .bg(Palette::bg_inset())
        .border_1()
        .border_color(Palette::hairline())
        .children((0..led_count).map(|idx| {
            let raw = colors.get(idx).copied().unwrap_or([0, 180, 255]);
            let display = if led_off { [22, 25, 33] } else { raw };
            let is_selected = sync_all_leds || selected_led == idx;
            let on_select = on_select_led.clone();

            div()
                .id(("zoom-led", idx))
                .flex_1()
                .h(px(28.0))
                .rounded(px(4.5))
                .bg(rgb_to_hsla(display))
                .border_2()
                .border_color(if is_selected {
                    gpui::white().into()
                } else {
                    rgba_to_hsla([255, 255, 255], 32)
                })
                .when(!led_off, |d| {
                    d.shadow(vec![BoxShadow {
                        color: rgba_to_hsla(display, 130),
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(8.0),
                        spread_radius: px(0.0),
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
        }))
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
        .when(!spec.enabled, |d| d.opacity(0.4))
        .child(
            div()
                .w(px(64.0))
                .text_size(spec.scale.sm())
                .text_color(Palette::text_secondary())
                .child(spec.label.to_string()),
        )
        .child(
            div()
                .id(spec.id)
                .relative()
                .flex_1()
                .h(px(18.0))
                .flex()
                .items_center()
                .when(spec.enabled, |d| {
                    d.cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                            cx.stop_propagation();
                            let bounds = bounds_for_down.get();
                            on_start_drag(ev, bounds, window, cx);
                        })
                })
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(6.0))
                        .rounded_full()
                        .bg(Palette::bg_inset())
                        .border_1()
                        .border_color(Palette::hairline())
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction))
                                .rounded_full()
                                .bg(fill_bg),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(fraction))
                        .ml(px(-6.0))
                        .w(px(12.0))
                        .h(px(12.0))
                        .rounded_full()
                        .bg(gpui::white())
                        .border_2()
                        .border_color(spec.fill_color)
                        .shadow(vec![BoxShadow {
                            color: rgba_to_hsla([0, 0, 0], 160),
                            offset: point(px(0.0), px(1.0)),
                            blur_radius: px(3.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }]),
                )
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
                .w(px(44.0))
                .text_size(spec.scale.sm())
                .text_color(Palette::text_primary())
                .child(spec.value_text),
        )
}

/// Picks dark or bright text for high contrast against arbitrary RGB swatches.
pub fn contrasting_text(rgb_val: [u8; 3]) -> Hsla {
    let luma = 0.299 * f32::from(rgb_val[0])
        + 0.587 * f32::from(rgb_val[1])
        + 0.114 * f32::from(rgb_val[2]);
    if luma > 150.0 {
        gpui::rgb(0x090A0D).into()
    } else {
        gpui::rgb(0xF2F4F9).into()
    }
}
