//! GPU-accelerated Simplified Chinese GPUI studio window for TridentRGB Lite.
//!
//! Designed with an anodized obsidian hardware-console hierarchy:
//! - Minimal titlebar with live hardware telemetry dots and a collapsible settings drawer
//! - Unified Hardware Stage where both DDR5 modules and Aura headers are directly clickable
//! - Borderless split lighting studio paired with a pinned bottom action bar
//! - On-demand `--ui` process spawned by `--tray`, releasing 100% of GPU memory on close

mod text_input;
mod theme;
mod widgets;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    canvas, div, img, point, prelude::*, px, size, App, BoxShadow, Bounds, Context,
    DispatchPhase, Entity, Image, ImageFormat, MouseButton, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, ScrollHandle, Subscription, Task, TitlebarOptions, Window, WindowAppearance,
    WindowBounds, WindowControlArea, WindowOptions,
};
use gpui_platform::application;

use crate::app_state::{AppState, TargetDevice};
use crate::aura_usb::controller::{open_live_aura, AuraMainboardController, HidapiAuraTransport};
use crate::config::{AppConfig, UiTheme, PROFILE_COUNT};
use crate::ene::controller::{EneController, EneDeviceInfo};
use crate::ene::registers::{EneDirection, EneMode, VERIFIED_CHANNEL_ORDER};
use crate::hal::pawnio::PawnIoSmbus;
use crate::probe;
use crate::startup::{is_auto_start_enabled, set_auto_start};
use crate::tray::{notify_tray, UI_WINDOW_TITLE, WM_APP_EXIT};

use self::text_input::{register_text_input_key_bindings, LineInput, LineInputEvent};
use self::theme::{
    discover_available_fonts, preload_custom_fonts, rgb_to_hsla, search_system_fonts, ThemeScale,
};
use self::widgets::{
    fraction_to_u8, pill_button, slider_fraction_from_x, slider_row, stage_mobo_card,
    stage_ram_card, sync_link_bridge, titlebar_telemetry_dot, toggle_switch, vertical_scrollbar,
    zoomed_led_strip, PillTone, SliderSpec,
};

const QUICK_SWATCHES: &[(&str, [u8; 3])] = &[
    ("纯白", [255, 255, 255]),
    ("冰蓝", [0, 180, 255]),
    ("炽红", [255, 40, 40]),
    ("翠绿", [30, 235, 90]),
    ("极光紫", [170, 60, 255]),
    ("暖金", [255, 175, 25]),
    ("珊瑚粉", [255, 70, 150]),
];

const APP_ICON_ICO: &[u8] = include_bytes!("../assets/app.ico");
const DEBOUNCE_PREVIEW_WAIT: Duration = Duration::from_millis(80);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveSlider {
    Rgb(usize),
    Brightness,
    Speed,
    FontSize,
    MainScroll,
    ModeScroll,
}

#[derive(Default)]
struct SliderBounds {
    rgb: [Rc<Cell<Bounds<Pixels>>>; 3],
    brightness: Rc<Cell<Bounds<Pixels>>>,
    speed: Rc<Cell<Bounds<Pixels>>>,
    font_size: Rc<Cell<Bounds<Pixels>>>,
    main_scroll: Rc<Cell<Bounds<Pixels>>>,
    mode_scroll: Rc<Cell<Bounds<Pixels>>>,
}

struct TridentUiView {
    state: AppState,
    config_path: PathBuf,
    last_config_mtime: Option<SystemTime>,
    bus: Option<PawnIoSmbus>,
    sticks: Vec<EneDeviceInfo>,
    hw_status: String,
    aura: Option<AuraMainboardController<HidapiAuraTransport>>,
    mobo_status: String,
    selected_led: usize,
    hex_input: Entity<LineInput>,
    font_input: Entity<LineInput>,
    slider_bounds: SliderBounds,
    active_drag: Rc<Cell<Option<(ActiveSlider, Bounds<Pixels>)>>>,
    settings_open: bool,
    last_message: Option<String>,
    allow_exit_tray: bool,
    tray_exit_notified: bool,
    available_fonts: Vec<&'static str>,
    system_font_names: Vec<String>,
    system_appearance: WindowAppearance,
    app_icon: Arc<Image>,
    main_scroll_handle: ScrollHandle,
    mode_scroll_handle: ScrollHandle,
    preview_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl TridentUiView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config_path = AppConfig::default_path();
        let last_config_mtime = std::fs::metadata(&config_path)
            .and_then(|m| m.modified())
            .ok();
        let mut cfg = AppConfig::load_or_default(&config_path);
        cfg.auto_start = is_auto_start_enabled();

        let available_fonts = discover_available_fonts();
        let system_font_names = cx.text_system().all_font_names();
        let state = AppState::new(cfg);

        let (bus, sticks, hw_status) = match probe::open_live_bus(None) {
            Ok(mut b) => match probe::discover_live_sticks(&mut b) {
                Ok(found) if found.is_empty() => (
                    Some(b),
                    found,
                    "PawnIO 已连接，但未检测到芝奇 DDR5 ENE 灯光控制器".to_string(),
                ),
                Ok(found) => {
                    let addrs: Vec<String> = found
                        .iter()
                        .map(|s| format!("0x{:02X}", s.addr))
                        .collect();
                    let status = format!(
                        "已识别 {} 条内存 ({}) · PawnIO 正常",
                        found.len(),
                        addrs.join(", ")
                    );
                    (Some(b), found, status)
                }
                Err(e) => (Some(b), Vec::new(), format!("探测失败: {}", e.user_message_zh())),
            },
            Err(e) => (None, Vec::new(), e.user_message_zh().to_string()),
        };

        let (aura, mobo_status) = match open_live_aura() {
            Ok(ctrl) => {
                let status = format!("主板 Aura 已连接 ({} 个通道)", ctrl.channels.len());
                (Some(ctrl), status)
            }
            Err(e) => (None, e.user_message_zh().to_string()),
        };

        let first_color = state.effective_selected_config().colors[0];
        let hex_input = cx.new(|cx| {
            LineInput::new(
                "hex-input-box",
                format_hex(first_color),
                "#00B4FF",
                7,
                Some(px(102.0)),
                cx,
            )
        });
        let hex_sub = cx.subscribe(&hex_input, |this, _, ev: &LineInputEvent, cx| {
            let (LineInputEvent::Changed(text) | LineInputEvent::Submitted(text)) = ev;
            if let Some(rgb) = parse_hex(text) {
                this.apply_selected_color(rgb, false, cx);
            }
        });

        let initial_font = state.draft.font_name.clone();
        let font_input = cx.new(|cx| {
            LineInput::new(
                "font-input-box",
                initial_font,
                "输入系统字体名 (回车应用)",
                64,
                None,
                cx,
            )
        });
        let font_sub = cx.subscribe(&font_input, |this, _, ev: &LineInputEvent, cx| match ev {
            LineInputEvent::Changed(_) => cx.notify(),
            LineInputEvent::Submitted(name) => this.apply_custom_font(name, cx),
        });
        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.reload_if_modified_externally(cx);
            }
        });
        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            this.system_appearance = window.appearance();
            cx.notify();
        });
        let system_appearance = window.appearance();
        let view_weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = view_weak.update(cx, |view, _| view.handle_window_closing());
            true
        });

        let app_icon = Arc::new(Image::from_bytes(ImageFormat::Ico, APP_ICON_ICO.to_vec()));

        Self {
            state,
            config_path,
            last_config_mtime,
            bus,
            sticks,
            hw_status,
            aura,
            mobo_status,
            selected_led: 0,
            hex_input,
            font_input,
            slider_bounds: SliderBounds::default(),
            active_drag: Rc::new(Cell::new(None)),
            settings_open: false,
            last_message: None,
            allow_exit_tray: false,
            tray_exit_notified: false,
            available_fonts,
            system_font_names,
            system_appearance,
            app_icon,
            main_scroll_handle: ScrollHandle::new(),
            mode_scroll_handle: ScrollHandle::new(),
            preview_task: None,
            _subscriptions: vec![hex_sub, font_sub, activation_sub, appearance_sub],
        }
    }

    fn theme_scale(&self) -> ThemeScale {
        ThemeScale::new(
            self.state.draft.theme,
            self.system_appearance,
            &self.state.draft.font_name,
            self.state.draft.font_size,
            &self.system_font_names,
        )
    }

    fn set_ui_theme(&mut self, theme: UiTheme, cx: &mut Context<Self>) {
        self.save_global_flags(|c| c.theme = theme);
        self.last_message = Some(format!("已切换界面主题: {}", theme.label_zh()));
        cx.notify();
    }

    fn reload_if_modified_externally(&mut self, cx: &mut Context<Self>) {
        let Ok(meta) = std::fs::metadata(&self.config_path) else {
            return;
        };
        let Ok(mtime) = meta.modified() else {
            return;
        };
        if self.last_config_mtime == Some(mtime) {
            return;
        }
        self.last_config_mtime = Some(mtime);
        let mut cfg = AppConfig::load_or_default(&self.config_path);
        cfg.auto_start = is_auto_start_enabled();
        self.state.sync_external_saved(cfg);
        self.sync_hex_from_selected_led(cx);
        cx.notify();
    }

    fn sync_hex_from_selected_led(&mut self, cx: &mut Context<Self>) {
        let stick = self.state.effective_selected_config();
        let color = stick
            .colors
            .get(self.selected_led)
            .copied()
            .unwrap_or(stick.colors[0]);
        let hex = format_hex(color);
        self.hex_input.update(cx, |input, cx| input.sync_text(&hex, cx));
    }

    fn apply_custom_font(&mut self, raw_name: &str, cx: &mut Context<Self>) {
        let trimmed = raw_name.trim();
        if trimmed.is_empty() {
            return;
        }
        // Prefer exact installed system font casing when matched case-insensitively.
        let resolved_name = self
            .system_font_names
            .iter()
            .find(|name| name.eq_ignore_ascii_case(trimmed))
            .cloned()
            .unwrap_or_else(|| trimmed.to_string());
        self.font_input
            .update(cx, |input, cx| input.sync_text(&resolved_name, cx));
        self.save_global_flags(|c| c.font_name = resolved_name.clone());
        self.last_message = Some(format!("已切换界面字体: {resolved_name}"));
        cx.notify();
    }

    fn schedule_debounced_preview(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.state.mark_edited(now);
        // Dropping an un-awaited Task cancels any superseded preview debounce timer.
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(DEBOUNCE_PREVIEW_WAIT + Duration::from_millis(5))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.state.take_due_preview(Instant::now()) {
                    view.push_preview_to_hardware();
                    cx.notify();
                }
            });
        }));
    }

    fn push_preview_to_hardware(&mut self) {
        let mut errors = Vec::new();
        if let Some(ref mut bus) = self.bus {
            for (idx, stick) in self.sticks.iter().enumerate() {
                let cmd = self.state.build_apply_command(idx);
                if let Err(e) = EneController::apply_stick(bus, stick, &cmd, VERIFIED_CHANNEL_ORDER)
                {
                    errors.push(format!("内存下发失败: {}", e.user_message_zh()));
                    break;
                }
            }
        }
        if let Some(ref mut aura) = self.aura {
            let mobo_cmd = self.state.build_mobo_apply_command();
            if let Err(e) = aura.apply_uniform(&mobo_cmd) {
                errors.push(format!("主板下发失败: {}", e.user_message_zh()));
            }
        }
        self.last_message = if errors.is_empty() {
            None
        } else {
            Some(errors.join(" | "))
        };
    }

    fn save_and_apply(&mut self, cx: &mut Context<Self>) {
        match self.state.apply(&self.config_path) {
            Ok(()) => {
                self.last_config_mtime = std::fs::metadata(&self.config_path)
                    .and_then(|m| m.modified())
                    .ok();
                self.push_preview_to_hardware();
                if self.last_message.is_none() {
                    self.last_message = Some("已应用并保存到 config.json".to_string());
                }
            }
            Err(e) => {
                self.last_message = Some(format!("保存配置失败: {e}"));
            }
        }
        cx.notify();
    }

    fn save_global_flags<F>(&mut self, patch: F)
    where
        F: FnMut(&mut AppConfig),
    {
        match self.state.save_global_flags(&self.config_path, patch) {
            Ok(()) => {
                self.last_config_mtime = std::fs::metadata(&self.config_path)
                    .and_then(|m| m.modified())
                    .ok();
            }
            Err(e) => {
                self.last_message = Some(format!("保存配置失败: {e}"));
            }
        }
    }

    fn apply_selected_color(&mut self, color: [u8; 3], sync_hex_box: bool, cx: &mut Context<Self>) {
        self.state.draft.led_off = false;
        let led_idx = self.selected_led;
        let stick = self.state.active_stick_mut();
        if stick.sync_leds_to_first {
            stick.colors.fill(color);
        } else if led_idx < stick.colors.len() {
            stick.colors[led_idx] = color;
        }
        if sync_hex_box {
            let hex = format_hex(color);
            self.hex_input.update(cx, |input, cx| input.sync_text(&hex, cx));
        }
        self.schedule_debounced_preview(cx);
        cx.notify();
    }

    fn apply_slider_position(
        &mut self,
        slider: ActiveSlider,
        bounds: Bounds<Pixels>,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let fraction = slider_fraction_from_x(bounds, pos.x);
        match slider {
            ActiveSlider::Rgb(channel) => {
                let mut color = self
                    .state
                    .effective_selected_config()
                    .colors
                    .get(self.selected_led)
                    .copied()
                    .unwrap_or([0, 180, 255]);
                let next_val = fraction_to_u8(fraction, 0, 255);
                if color[channel] != next_val {
                    color[channel] = next_val;
                    self.apply_selected_color(color, true, cx);
                }
            }
            ActiveSlider::Brightness => {
                let next = fraction_to_u8(fraction, 0, 100);
                if self.state.active_stick_mut().brightness != next {
                    self.state.active_stick_mut().brightness = next;
                    self.schedule_debounced_preview(cx);
                    cx.notify();
                }
            }
            ActiveSlider::Speed => {
                // UI displays 1 (慢) .. 5 (快), mapped to ENE register 4 .. 0.
                let ui_speed = fraction_to_u8(fraction, 1, 5);
                let hw_speed = 5u8.saturating_sub(ui_speed);
                if self.state.active_stick_mut().speed != hw_speed {
                    self.state.active_stick_mut().speed = hw_speed;
                    self.schedule_debounced_preview(cx);
                    cx.notify();
                }
            }
            ActiveSlider::FontSize => {
                let next_size = fraction_to_u8(fraction, 12, 22);
                if self.state.draft.font_size != next_size {
                    self.save_global_flags(|c| c.font_size = next_size);
                    cx.notify();
                }
            }
            ActiveSlider::MainScroll | ActiveSlider::ModeScroll => {
                let handle = if slider == ActiveSlider::MainScroll {
                    &self.main_scroll_handle
                } else {
                    &self.mode_scroll_handle
                };
                let max_y = handle.max_offset().y;
                if bounds.size.height > px(0.0) && max_y > px(0.0) {
                    let y_frac = ((pos.y - bounds.top()) / bounds.size.height).clamp(0.0, 1.0);
                    handle.set_offset(point(px(0.0), -(max_y * y_frac)));
                    cx.notify();
                }
            }
        }
    }

    fn handle_window_closing(&mut self) {
        if !self.allow_exit_tray
            && !self.state.draft.minimize_to_tray_on_close
            && !self.tray_exit_notified
        {
            self.tray_exit_notified = true;
            notify_tray(WM_APP_EXIT);
        }
    }

    fn exit_entire_app(&mut self, window: &mut Window) {
        self.allow_exit_tray = true;
        if !self.tray_exit_notified {
            self.tray_exit_notified = true;
            notify_tray(WM_APP_EXIT);
        }
        window.remove_window();
    }

    /// Renders the 3-mode theme segmented button group (`系统 / 浅色 / 深色`).
    fn render_theme_segmented_group(
        &self,
        id_prefix: &'static str,
        compact: bool,
        scale: &ThemeScale,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = scale.palette;
        let current_theme = self.state.draft.theme;
        let entity = cx.entity();

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(7.0))
            .bg(p.bg_inset)
            .border_1()
            .border_color(p.hairline)
            .children(UiTheme::ALL.iter().copied().map(|mode| {
                let selected = mode == current_theme;
                let view = entity.clone();
                let label = if compact {
                    let short = match mode {
                        UiTheme::System => "系统",
                        UiTheme::Light => "浅色",
                        UiTheme::Dark => "深色",
                    };
                    format!("{} {short}", mode.icon_prefix())
                } else {
                    format!("{} {}", mode.icon_prefix(), mode.label_zh())
                };
                pill_button(
                    format!("{id_prefix}-{}", mode.label_zh()),
                    label,
                    if selected {
                        PillTone::Selected
                    } else {
                        PillTone::Ghost
                    },
                    true,
                    scale.xs(),
                    p,
                    move |_, cx| {
                        view.update(cx, |this, cx| this.set_ui_theme(mode, cx));
                    },
                )
            }))
    }

    fn render_titlebar(&self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let p = scale.palette;
        let entity = cx.entity();
        let ram_ok = !self.sticks.is_empty();
        let mobo_ok = self.aura.is_some();

        div()
            .h(px(38.0))
            .px(px(14.0))
            .bg(p.bg_titlebar)
            .border_b_1()
            .border_color(p.hairline)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .id("titlebar-drag-area")
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .window_control_area(WindowControlArea::Drag)
                    .child(img(self.app_icon.clone()).w(px(18.0)).h(px(18.0)))
                    .child(
                        div()
                            .text_size(scale.base())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("TridentRGB Lite"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(titlebar_telemetry_dot(ram_ok, "内存", scale))
                    .child(titlebar_telemetry_dot(mobo_ok, "主板", scale))
                    .child(div().w(px(1.0)).h(px(14.0)).mx(px(2.0)).bg(p.hairline))
                    .child(self.render_theme_segmented_group("tb-theme", true, scale, cx))
                    .child({
                        let view = entity;
                        pill_button(
                            "btn-open-settings",
                            "⚙ 设置",
                            if self.settings_open {
                                PillTone::Selected
                            } else {
                                PillTone::Ghost
                            },
                            true,
                            scale.xs(),
                            p,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.settings_open = !this.settings_open;
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child(
                        div()
                            .id("win-btn-min")
                            .w(px(26.0))
                            .h(px(24.0))
                            .rounded(px(5.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(scale.sm())
                            .text_color(p.text_secondary)
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.bg_control_hover))
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.minimize_window();
                            })
                            .child("—"),
                    )
                    .child(
                        div()
                            .id("win-btn-close")
                            .w(px(26.0))
                            .h(px(24.0))
                            .rounded(px(5.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(scale.sm())
                            .text_color(p.text_secondary)
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.danger_soft).text_color(p.danger))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, _| {
                                    this.handle_window_closing();
                                    window.remove_window();
                                }),
                            )
                            .child("✕"),
                    ),
            )
    }

    fn render_profile_bar(&self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let p = scale.palette;
        let led_off = self.state.draft.led_off;
        let active_profile = self.state.draft.active_profile;
        let entity = cx.entity();

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(16.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(p.hairline)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        // Unified segmented profile rail
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .p(px(3.0))
                            .rounded(px(8.0))
                            .bg(p.bg_inset)
                            .border_1()
                            .border_color(p.hairline)
                            .children((0..PROFILE_COUNT).map(|idx| {
                                let selected = !led_off && active_profile == idx;
                                let view = entity.clone();
                                pill_button(
                                    format!("profile-{idx}"),
                                    format!("配置 {}", idx + 1),
                                    if selected {
                                        PillTone::Selected
                                    } else {
                                        PillTone::Ghost
                                    },
                                    true,
                                    scale.sm(),
                                    p,
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.state.select_profile(idx);
                                            this.sync_hex_from_selected_led(cx);
                                            this.save_global_flags(|c| {
                                                c.active_profile = idx;
                                                c.led_off = false;
                                            });
                                            this.push_preview_to_hardware();
                                            cx.notify();
                                        });
                                    },
                                )
                            })),
                    )
                    .child({
                        let view = entity;
                        pill_button(
                            "led-off-btn",
                            if led_off {
                                "● 已关灯 (点击恢复)"
                            } else {
                                "⏻ 一键关灯"
                            },
                            if led_off {
                                PillTone::DangerActive
                            } else {
                                PillTone::Danger
                            },
                            true,
                            scale.sm(),
                            p,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.state.toggle_led_off();
                                    let next_off = this.state.draft.led_off;
                                    this.save_global_flags(|c| c.led_off = next_off);
                                    this.push_preview_to_hardware();
                                    cx.notify();
                                });
                            },
                        )
                    }),
            )
            // Only show hardware diagnostic banner if RAM bus/sticks are unavailable.
            .when(self.bus.is_none() || self.sticks.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(p.danger_soft)
                        .border_1()
                        .border_color(p.danger)
                        .text_size(scale.xs())
                        .text_color(p.danger)
                        .child(format!(
                            "⚠ 内存灯光通道未就绪（{}），请确认以管理员身份从 dist 目录启动。",
                            self.hw_status
                        )),
                )
            })
    }

    fn render_hardware_stage(&self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let profile = self.state.active_profile();
        let sync_sticks = profile.sync_sticks;
        let sync_mobo = profile.sync_mobo;
        let led_off = self.state.draft.led_off;
        let selected_target = self.state.selected_target;
        let entity = cx.entity();

        let stick0_cfg = self.state.effective_stick_config(0);
        let stick1_cfg = self.state.effective_stick_config(1);
        let mobo_cfg = self.state.effective_mobo_config();

        let stick0_selected = selected_target == TargetDevice::Stick(0)
            || (sync_sticks && matches!(selected_target, TargetDevice::Stick(_)));
        let stick1_selected = !sync_sticks && selected_target == TargetDevice::Stick(1);
        let mobo_selected = !sync_mobo && selected_target == TargetDevice::Motherboard;

        let stick0_led_count = self.sticks.first().map(|s| s.led_count as usize).unwrap_or(8);
        let stick1_led_count = self.sticks.get(1).map(|s| s.led_count as usize).unwrap_or(8);

        let stick0_sub = if led_off {
            "已熄灭".to_string()
        } else {
            stick0_cfg.mode.label_zh().to_string()
        };
        let stick1_sub = if sync_sticks {
            "同步条 1".to_string()
        } else if led_off {
            "已熄灭".to_string()
        } else {
            stick1_cfg.mode.label_zh().to_string()
        };
        let mobo_sub = if sync_mobo {
            "同步内存".to_string()
        } else if led_off {
            "已熄灭".to_string()
        } else {
            mobo_cfg.mode.label_zh().to_string()
        };

        div()
            .flex()
            .flex_row()
            .items_stretch()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(scale.palette.hairline)
            .child({
                let view = entity.clone();
                stage_ram_card(
                    "stage-ram-0",
                    "内存条 1 (左)",
                    stick0_sub,
                    &stick0_cfg.colors,
                    stick0_led_count,
                    led_off,
                    stick0_selected,
                    false,
                    scale,
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.state.selected_stick = 0;
                            this.state.selected_target = TargetDevice::Stick(0);
                            this.sync_hex_from_selected_led(cx);
                            cx.notify();
                        });
                    },
                )
            })
            .child({
                let view = entity.clone();
                sync_link_bridge("bridge-sync-sticks", "双条", sync_sticks, scale, move |_, cx| {
                    view.update(cx, |this, cx| {
                        let next = !this.state.active_profile().sync_sticks;
                        this.state.set_sync_sticks(next);
                        this.sync_hex_from_selected_led(cx);
                        this.schedule_debounced_preview(cx);
                        cx.notify();
                    });
                })
            })
            .child({
                let view = entity.clone();
                stage_ram_card(
                    "stage-ram-1",
                    "内存条 2 (右)",
                    stick1_sub,
                    &stick1_cfg.colors,
                    stick1_led_count,
                    led_off,
                    stick1_selected,
                    sync_sticks,
                    scale,
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.state.selected_stick = 1;
                            this.state.selected_target = TargetDevice::Stick(1);
                            this.sync_hex_from_selected_led(cx);
                            cx.notify();
                        });
                    },
                )
            })
            .child({
                let view = entity.clone();
                sync_link_bridge("bridge-sync-mobo", "主板", sync_mobo, scale, move |_, cx| {
                    view.update(cx, |this, cx| {
                        let next = !this.state.active_profile().sync_mobo;
                        this.state.set_sync_mobo(next);
                        this.sync_hex_from_selected_led(cx);
                        this.schedule_debounced_preview(cx);
                        cx.notify();
                    });
                })
            })
            .child({
                let view = entity;
                stage_mobo_card(
                    mobo_sub,
                    mobo_cfg.colors[0],
                    led_off,
                    mobo_selected,
                    sync_mobo,
                    scale,
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.state.selected_target = TargetDevice::Motherboard;
                            this.selected_led = 0;
                            this.sync_hex_from_selected_led(cx);
                            cx.notify();
                        });
                    },
                )
            })
    }

    fn render_mode_pane(&self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let is_mobo = self.state.selected_target == TargetDevice::Motherboard;
        let supports_mode_14 = !is_mobo
            && self
                .sticks
                .get(self.state.selected_stick)
                .map(|s| s.supports_mode_14)
                .unwrap_or(false);
        let current_mode = self.state.effective_selected_config().mode;
        let entity = cx.entity();

        let p = scale.palette;
        div()
            .w(px(210.0))
            .min_h_0()
            .flex()
            .flex_col()
            .px(px(12.0))
            .py(px(10.0))
            .border_r_1()
            .border_color(p.hairline)
            .child(
                div()
                    .pb(px(7.0))
                    .text_size(scale.xs())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_muted)
                    .child("灯效模式"),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("mode-scroll-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.mode_scroll_handle)
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .children(
                                EneMode::ALL_UI_MODES
                                    .iter()
                                    .copied()
                                    .filter(|&m| m != EneMode::DoubleFade || supports_mode_14)
                                    .filter(|&m| !is_mobo || m != EneMode::Direct)
                                    .map(|mode| {
                                        let selected = current_mode == mode;
                                        let view = entity.clone();
                                        div()
                                            .id(("mode-item", mode as usize))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .px(px(8.0))
                                            .py(px(5.5))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(if selected {
                                                p.bg_elevated
                                            } else {
                                                gpui::transparent_black()
                                            })
                                            .hover(move |s| {
                                                if selected {
                                                    s
                                                } else {
                                                    s.bg(p.bg_control)
                                                }
                                            })
                                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.state.draft.led_off = false;
                                                    this.state.active_stick_mut().mode = mode;
                                                    this.schedule_debounced_preview(cx);
                                                    cx.notify();
                                                });
                                            })
                                            .child(
                                                div()
                                                    .w(px(2.5))
                                                    .h(px(13.0))
                                                    .rounded_full()
                                                    .bg(if selected {
                                                        p.accent
                                                    } else {
                                                        gpui::transparent_black()
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(scale.sm())
                                                    .font_weight(if selected {
                                                        gpui::FontWeight::SEMIBOLD
                                                    } else {
                                                        gpui::FontWeight::NORMAL
                                                    })
                                                    .text_color(if selected {
                                                        p.text_primary
                                                    } else {
                                                        p.text_secondary
                                                    })
                                                    .child(mode.label_zh()),
                                            )
                                    }),
                            ),
                    )
                    .child({
                        let view = entity;
                        vertical_scrollbar(
                            "mode-scrollbar",
                            self.mode_scroll_handle.clone(),
                            self.slider_bounds.mode_scroll.clone(),
                            p,
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.active_drag.set(Some((ActiveSlider::ModeScroll, bounds)));
                                    this.apply_slider_position(
                                        ActiveSlider::ModeScroll,
                                        bounds,
                                        ev.position,
                                        cx,
                                    );
                                });
                            },
                        )
                    }),
            )
    }

    fn render_editor_pane(&mut self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let is_mobo = self.state.selected_target == TargetDevice::Motherboard;
        let sync_sticks = self.state.active_profile().sync_sticks;
        let led_count = if is_mobo {
            1
        } else {
            self.sticks
                .get(self.state.selected_stick)
                .map(|s| s.led_count as usize)
                .unwrap_or(8)
        };
        let active = self.state.effective_selected_config().clone();
        let custom_colors = active.mode.uses_custom_colors();
        let led_off = self.state.draft.led_off;
        let color = active
            .colors
            .get(self.selected_led)
            .copied()
            .unwrap_or(active.colors[0]);

        let target_heading = match self.state.selected_target {
            TargetDevice::Motherboard => "主板与 5V ARGB 灯区",
            TargetDevice::Stick(_) if sync_sticks => "双条内存 · 灯珠调色",
            TargetDevice::Stick(0) => "内存条 1 (左) · 灯珠调色",
            TargetDevice::Stick(_) => "内存条 2 (右) · 灯珠调色",
        };

        let p = scale.palette;
        let hex_size = scale.sm();
        let hex_font = scale.font_family.clone();
        self.hex_input.update(cx, |input, _| {
            input.configure(custom_colors, hex_size, hex_font, p);
        });

        let entity = cx.entity();
        let ui_speed = 5u8.saturating_sub(active.speed.min(4)).clamp(1, 5);
        let rgb_channels = [
            ("红 (R)", 0usize, gpui::rgb(0xF43F5E).into()),
            ("绿 (G)", 1usize, gpui::rgb(0x22C55E).into()),
            ("蓝 (B)", 2usize, gpui::rgb(0x38BDF8).into()),
        ];

        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .px(px(18.0))
            .py(px(12.0))
            // Section header & Sync All LEDs switch
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(scale.heading())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(target_heading),
                    )
                    .when(!is_mobo, |d| {
                        let view = entity.clone();
                        let sync_leds = active.sync_leds_to_first;
                        d.child(toggle_switch(
                            "toggle-sync-leds",
                            "同步所有灯珠",
                            sync_leds,
                            true,
                            scale,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let selected_led = this.selected_led;
                                    let s = this.state.active_stick_mut();
                                    let next = !s.sync_leds_to_first;
                                    s.sync_leds_to_first = next;
                                    if next {
                                        let c = s
                                            .colors
                                            .get(selected_led)
                                            .copied()
                                            .unwrap_or(s.colors[0]);
                                        s.colors.fill(c);
                                    }
                                    this.schedule_debounced_preview(cx);
                                    cx.notify();
                                });
                            },
                        ))
                    }),
            )
            // Zoomed clickable 8-LED bar or Motherboard hint
            .child(if is_mobo {
                div()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(6.0))
                    .bg(p.bg_inset)
                    .border_1()
                    .border_color(p.hairline)
                    .text_size(scale.sm())
                    .text_color(p.text_secondary)
                    .child("统一调节主板板载灯区与机箱 5V ARGB 接口颜色及亮度")
            } else {
                let view = entity.clone();
                zoomed_led_strip(
                    &active.colors,
                    led_count,
                    self.selected_led,
                    active.sync_leds_to_first,
                    led_off,
                    scale,
                    move |idx, _, cx| {
                        view.update(cx, |this, cx| {
                            this.selected_led = idx;
                            this.sync_hex_from_selected_led(cx);
                            cx.notify();
                        });
                    },
                )
            })
            // Color swatches + HEX row + R/G/B sliders (directly on surface, no box clutter)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(9.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(7.0))
                                    .children(QUICK_SWATCHES.iter().enumerate().map(
                                        |(idx, &(_name, sw))| {
                                            let view = entity.clone();
                                            let active_swatch = color == sw;
                                            div()
                                                .id(("swatch", idx))
                                                .w(px(22.0))
                                                .h(px(22.0))
                                                .rounded_full()
                                                .bg(rgb_to_hsla(sw))
                                                .border_2()
                                                .border_color(if active_swatch {
                                                    p.led_selection_border
                                                } else {
                                                    p.hairline_strong
                                                })
                                                .when(custom_colors, |d| {
                                                    d.cursor_pointer().on_mouse_down(
                                                        MouseButton::Left,
                                                        move |_, _, cx| {
                                                            view.update(cx, |this, cx| {
                                                                this.apply_selected_color(
                                                                    sw, true, cx,
                                                                );
                                                            });
                                                        },
                                                    )
                                                })
                                                .when(!custom_colors, |d| d.opacity(0.4))
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .w(px(22.0))
                                            .h(px(22.0))
                                            .rounded(px(5.0))
                                            .bg(rgb_to_hsla(color))
                                            .border_1()
                                            .border_color(p.hairline_strong),
                                    )
                                    .child(self.hex_input.clone()),
                            ),
                    )
                    .children(rgb_channels.into_iter().map(|(label, ch_idx, fill_hsla)| {
                        let view = entity.clone();
                        let val = color[ch_idx];
                        let id = match ch_idx {
                            0 => "slider-r",
                            1 => "slider-g",
                            _ => "slider-b",
                        };
                        slider_row(
                            SliderSpec {
                                id,
                                label,
                                value_text: format!("{val}"),
                                fraction: f32::from(val) / 255.0,
                                fill_color: fill_hsla,
                                track_gradient: Some((p.bg_inset, fill_hsla)),
                                enabled: custom_colors,
                                scale,
                                bounds_slot: self.slider_bounds.rgb[ch_idx].clone(),
                            },
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    let target = ActiveSlider::Rgb(ch_idx);
                                    this.active_drag.set(Some((target, bounds)));
                                    this.apply_slider_position(target, bounds, ev.position, cx);
                                });
                            },
                        )
                    })),
            )
            // Hairline divider before optical dynamics
            .child(div().h(px(1.0)).w_full().bg(p.hairline))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child({
                        let view = entity.clone();
                        slider_row(
                            SliderSpec {
                                id: "slider-brightness",
                                label: "亮度",
                                value_text: format!("{}%", active.brightness),
                                fraction: f32::from(active.brightness.min(100)) / 100.0,
                                fill_color: p.accent,
                                track_gradient: None,
                                enabled: custom_colors,
                                scale,
                                bounds_slot: self.slider_bounds.brightness.clone(),
                            },
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.active_drag.set(Some((ActiveSlider::Brightness, bounds)));
                                    this.apply_slider_position(
                                        ActiveSlider::Brightness,
                                        bounds,
                                        ev.position,
                                        cx,
                                    );
                                });
                            },
                        )
                    })
                    .when(!custom_colors, |d| {
                        d.child(
                            div()
                                .text_size(scale.xs())
                                .text_color(p.text_muted)
                                .child("当前为内存内置预设灯效，颜色与亮度由硬件固定"),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(14.0))
                            .child(div().flex_1().child({
                                let view = entity.clone();
                                let speed_enabled = !is_mobo && active.mode.uses_speed();
                                slider_row(
                                    SliderSpec {
                                        id: "slider-speed",
                                        label: "速度",
                                        value_text: format!("{ui_speed}/5"),
                                        fraction: f32::from(ui_speed - 1) / 4.0,
                                        fill_color: p.secondary_accent,
                                        track_gradient: None,
                                        enabled: speed_enabled,
                                        scale,
                                        bounds_slot: self.slider_bounds.speed.clone(),
                                    },
                                    move |ev, bounds, _, cx| {
                                        view.update(cx, |this, cx| {
                                            this.active_drag.set(Some((ActiveSlider::Speed, bounds)));
                                            this.apply_slider_position(
                                                ActiveSlider::Speed,
                                                bounds,
                                                ev.position,
                                                cx,
                                            );
                                        });
                                    },
                                )
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .when(is_mobo || !active.mode.uses_direction(), |d| {
                                        d.opacity(0.4)
                                    })
                                    .child(
                                        div()
                                            .text_size(scale.sm())
                                            .text_color(p.text_secondary)
                                            .child("方向"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .gap(px(3.0))
                                            .p(px(2.0))
                                            .rounded(px(6.0))
                                            .bg(p.bg_inset)
                                            .border_1()
                                            .border_color(p.hairline)
                                            .child({
                                                let view = entity.clone();
                                                let enabled =
                                                    !is_mobo && active.mode.uses_direction();
                                                pill_button(
                                                    "dir-forward",
                                                    "默认",
                                                    if active.direction == EneDirection::Forward {
                                                        PillTone::Selected
                                                    } else {
                                                        PillTone::Ghost
                                                    },
                                                    enabled,
                                                    scale.xs(),
                                                    p,
                                                    move |_, cx| {
                                                        view.update(cx, |this, cx| {
                                                            this.state.active_stick_mut().direction =
                                                                EneDirection::Forward;
                                                            this.schedule_debounced_preview(cx);
                                                            cx.notify();
                                                        });
                                                    },
                                                )
                                            })
                                            .child({
                                                let view = entity;
                                                let enabled =
                                                    !is_mobo && active.mode.uses_direction();
                                                pill_button(
                                                    "dir-reverse",
                                                    "反方向",
                                                    if active.direction == EneDirection::Reverse {
                                                        PillTone::Selected
                                                    } else {
                                                        PillTone::Ghost
                                                    },
                                                    enabled,
                                                    scale.xs(),
                                                    p,
                                                    move |_, cx| {
                                                        view.update(cx, |this, cx| {
                                                            this.state.active_stick_mut().direction =
                                                                EneDirection::Reverse;
                                                            this.schedule_debounced_preview(cx);
                                                            cx.notify();
                                                        });
                                                    },
                                                )
                                            }),
                                    ),
                            ),
                    ),
            )
    }

    fn render_sticky_footer(&self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let p = scale.palette;
        let entity = cx.entity();
        let (status_color, status_text) = if let Some(ref msg) = self.last_message {
            (p.accent, msg.clone())
        } else if self.state.dirty {
            (p.warn, "有未保存的灯光调整，点击右侧应用保存".to_string())
        } else {
            (p.ok, "配置已同步至硬件".to_string())
        };
        let apply_label = if self.state.dirty {
            "应用并保存 *"
        } else {
            "应用并保存"
        };

        div()
            .h(px(48.0))
            .px(px(16.0))
            .bg(p.bg_titlebar)
            .border_t_1()
            .border_color(p.hairline)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
                    .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(status_color))
                    .child(
                        div()
                            .text_size(scale.xs())
                            .text_color(p.text_secondary)
                            .child(status_text),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child({
                        let view = entity.clone();
                        pill_button(
                            "btn-rainbow",
                            "恢复默认彩虹",
                            PillTone::Ghost,
                            true,
                            scale.sm(),
                            p,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.state.restore_default_rainbow();
                                    this.sync_hex_from_selected_led(cx);
                                    this.push_preview_to_hardware();
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let view = entity.clone();
                        pill_button(
                            "btn-reset",
                            "重置",
                            PillTone::Normal,
                            true,
                            scale.sm(),
                            p,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.state.reset();
                                    this.sync_hex_from_selected_led(cx);
                                    this.push_preview_to_hardware();
                                    this.last_message = Some("已撤销未保存的修改".to_string());
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let view = entity;
                        pill_button(
                            "btn-apply-save",
                            apply_label,
                            PillTone::Primary,
                            true,
                            scale.sm(),
                            p,
                            move |_, cx| {
                                view.update(cx, |this, cx| this.save_and_apply(cx));
                            },
                        )
                    }),
            )
    }

    fn render_settings_drawer(&mut self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let p = scale.palette;
        let entity = cx.entity();
        let auto_start = self.state.draft.auto_start;
        let min_to_tray = self.state.draft.minimize_to_tray_on_close;
        let exit_after = self.state.draft.startup_exit_after_apply;
        let sleep_led_off = self.state.draft.sleep_led_off;
        let current_font = self.state.draft.font_name.clone();
        let font_size = self.state.draft.font_size;

        let font_input_size = scale.xs();
        let font_input_family = scale.font_family.clone();
        let typed_font = self.font_input.read(cx).text().to_string();
        self.font_input.update(cx, |input, _| {
            input.configure(true, font_input_size, font_input_family, p);
        });
        let font_matches = search_system_fonts(&typed_font, &self.system_font_names, 4);

        div()
            .id("settings-drawer")
            .occlude()
            .absolute()
            .top(px(42.0))
            .right(px(12.0))
            .w(px(356.0))
            .max_h(px(540.0))
            .overflow_y_scroll()
            .p(px(14.0))
            .rounded(px(10.0))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.hairline_strong)
            .shadow(vec![BoxShadow {
                color: p.shadow_tint,
                offset: point(px(0.0), px(8.0)),
                blur_radius: px(24.0),
                spread_radius: px(2.0),
                inset: false,
            }])
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .flex()
            .flex_col()
            .gap(px(10.0))
            // Header
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pb(px(6.0))
                    .border_b_1()
                    .border_color(p.hairline)
                    .child(
                        div()
                            .text_size(scale.base())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("系统与界面设置"),
                    )
                    .child({
                        let view = entity.clone();
                        pill_button(
                            "btn-close-settings",
                            "收起",
                            PillTone::Ghost,
                            true,
                            scale.xs(),
                            p,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.settings_open = false;
                                    cx.notify();
                                });
                            },
                        )
                    }),
            )
            // Startup & Tray toggles
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(
                        div()
                            .text_size(scale.xs())
                            .text_color(p.text_muted)
                            .child("启动与驻留策略"),
                    )
                    .child({
                        let view = entity.clone();
                        toggle_switch(
                            "toggle-auto-start",
                            "开机自启",
                            auto_start,
                            true,
                            scale,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let next = !this.state.draft.auto_start;
                                    if let Ok(exe) = std::env::current_exe() {
                                        match set_auto_start(next, &exe) {
                                            Ok(()) => {
                                                this.save_global_flags(|c| c.auto_start = next);
                                            }
                                            Err(e) => {
                                                this.last_message = Some(e);
                                            }
                                        }
                                    }
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let view = entity.clone();
                        toggle_switch(
                            "toggle-min-tray",
                            "关闭窗口时最小化到托盘",
                            min_to_tray,
                            true,
                            scale,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let next = !this.state.draft.minimize_to_tray_on_close;
                                    this.save_global_flags(|c| c.minimize_to_tray_on_close = next);
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let view = entity.clone();
                        toggle_switch(
                            "toggle-exit-after",
                            "开机应用后自动退出 (0 MB 常驻)",
                            exit_after,
                            true,
                            scale,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let next = !this.state.draft.startup_exit_after_apply;
                                    this.save_global_flags(|c| c.startup_exit_after_apply = next);
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let view = entity.clone();
                        toggle_switch(
                            "toggle-sleep-off",
                            "系统睡眠时自动熄灭灯光 (唤醒自动恢复)",
                            sleep_led_off,
                            true,
                            scale,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let next = !this.state.draft.sleep_led_off;
                                    this.save_global_flags(|c| c.sleep_led_off = next);
                                    cx.notify();
                                });
                            },
                        )
                    }),
            )
            .child(div().h(px(1.0)).w_full().bg(p.hairline))
            // Theme switcher section
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(scale.xs())
                            .text_color(p.text_muted)
                            .child("界面主题"),
                    )
                    .child(self.render_theme_segmented_group("drawer-theme", false, scale, cx)),
            )
            .child(div().h(px(1.0)).w_full().bg(p.hairline))
            // Font & size section
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(
                        div()
                            .text_size(scale.xs())
                            .text_color(p.text_muted)
                            .child("界面字体与字号"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(5.0))
                            .children(self.available_fonts.iter().enumerate().map(|(idx, &name)| {
                                let selected = name == current_font;
                                let view = entity.clone();
                                pill_button(
                                    format!("font-pill-{idx}"),
                                    name,
                                    if selected {
                                        PillTone::Selected
                                    } else {
                                        PillTone::Normal
                                    },
                                    true,
                                    scale.xs(),
                                    p,
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.apply_custom_font(name, cx);
                                        });
                                    },
                                )
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(scale.xs())
                                    .text_color(p.text_secondary)
                                    .child("自定义:"),
                            )
                            .child(self.font_input.clone())
                            .child({
                                let view = entity.clone();
                                pill_button(
                                    "btn-apply-custom-font",
                                    "应用",
                                    PillTone::Normal,
                                    true,
                                    scale.xs(),
                                    p,
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            let typed = this.font_input.read(cx).text().to_string();
                                            this.apply_custom_font(&typed, cx);
                                        });
                                    },
                                )
                            }),
                    )
                    .when(!font_matches.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(4.0))
                                .children(font_matches.into_iter().enumerate().map(
                                    |(idx, matched)| {
                                        let view = entity.clone();
                                        let label = matched.clone();
                                        let is_curr = matched.eq_ignore_ascii_case(&current_font);
                                        pill_button(
                                            format!("font-match-{idx}"),
                                            label,
                                            if is_curr {
                                                PillTone::Selected
                                            } else {
                                                PillTone::Ghost
                                            },
                                            true,
                                            scale.xs(),
                                            p,
                                            move |_, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.apply_custom_font(&matched, cx);
                                                });
                                            },
                                        )
                                    },
                                )),
                        )
                    })
                    .child({
                        let view = entity.clone();
                        slider_row(
                            SliderSpec {
                                id: "slider-font-size",
                                label: "字号",
                                value_text: format!("{font_size} pt"),
                                fraction: f32::from(font_size.clamp(12, 22) - 12) / 10.0,
                                fill_color: p.accent,
                                track_gradient: None,
                                enabled: true,
                                scale,
                                bounds_slot: self.slider_bounds.font_size.clone(),
                            },
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.active_drag.set(Some((ActiveSlider::FontSize, bounds)));
                                    this.apply_slider_position(
                                        ActiveSlider::FontSize,
                                        bounds,
                                        ev.position,
                                        cx,
                                    );
                                });
                            },
                        )
                    }),
            )
            .child(div().h(px(1.0)).w_full().bg(p.hairline))
            // Hardware diagnostics + full exit
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(scale.xs())
                            .text_color(p.text_muted)
                            .child(format!("内存: {}", self.hw_status)),
                    )
                    .child(
                        div()
                            .text_size(scale.xs())
                            .text_color(p.text_muted)
                            .child(format!("主板: {}", self.mobo_status)),
                    ),
            )
            .child(
                div()
                    .pt(px(4.0))
                    .flex()
                    .justify_end()
                    .child(pill_button(
                        "btn-exit-all",
                        "退出整个软件 (含托盘)",
                        PillTone::Danger,
                        true,
                        scale.xs(),
                        p,
                        move |window, cx| {
                            entity.update(cx, |this, _| this.exit_entire_app(window));
                        },
                    )),
            )
    }
}

impl Render for TridentUiView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = self.theme_scale();
        let p = scale.palette;
        let drag_for_move = self.active_drag.clone();
        let drag_for_up = self.active_drag.clone();
        let view_for_move = cx.entity().downgrade();

        div()
            .id("trident-root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg_surface)
            .font_family(scale.font_family.clone())
            .font_weight(scale.font_weight)
            .text_color(p.text_primary)
            // Window-level capture listeners keep slider dragging working even inside
            // `.occlude()` overlays (such as the settings drawer) or outside narrow tracks.
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let drag_move = drag_for_move.clone();
                        let view_move = view_for_move.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                if let Some((slider, bounds)) = drag_move.get() {
                                    let _ = view_move.update(cx, |this, cx| {
                                        this.apply_slider_position(slider, bounds, ev.position, cx);
                                    });
                                }
                            }
                        });

                        let drag_up = drag_for_up.clone();
                        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, _| {
                            if phase == DispatchPhase::Capture
                                && ev.button == MouseButton::Left
                                && drag_up.get().is_some()
                            {
                                drag_up.set(None);
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
            .child(self.render_titlebar(&scale, cx))
            .child(self.render_profile_bar(&scale, cx))
            // Center scrollable workspace (only overflows if window is resized small or font > 20pt)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .child(
                        div()
                            .id("main-content-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.main_scroll_handle)
                            .flex()
                            .flex_col()
                            .child(self.render_hardware_stage(&scale, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_h(px(300.0))
                                    .flex()
                                    .flex_row()
                                    .child(self.render_mode_pane(&scale, cx))
                                    .child(self.render_editor_pane(&scale, cx)),
                            ),
                    )
                    .child({
                        let view = cx.entity();
                        vertical_scrollbar(
                            "main-scrollbar",
                            self.main_scroll_handle.clone(),
                            self.slider_bounds.main_scroll.clone(),
                            p,
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.active_drag.set(Some((ActiveSlider::MainScroll, bounds)));
                                    this.apply_slider_position(
                                        ActiveSlider::MainScroll,
                                        bounds,
                                        ev.position,
                                        cx,
                                    );
                                });
                            },
                        )
                    }),
            )
            .child(self.render_sticky_footer(&scale, cx))
            .when(self.settings_open, |d| {
                d.child(
                    div()
                        .id("settings-backdrop")
                        .occlude()
                        .absolute()
                        .top(px(38.0))
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.settings_open = false;
                                cx.notify();
                            }),
                        ),
                )
                .child(self.render_settings_drawer(&scale, cx))
            })
    }
}

pub(crate) fn format_hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Parses a `#RRGGBB` or `RRGGBB` string into `[r, g, b]`, safely rejecting non-ASCII text.
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let clean = s.trim().trim_start_matches('#');
    if !clean.is_ascii() || clean.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
    Some([r, g, b])
}

/// Launches the on-demand GPUI Chinese configuration window centered on the primary display.
pub fn run_ui_window() -> Result<(), String> {
    let open_error: Rc<std::cell::RefCell<Option<String>>> = Rc::new(std::cell::RefCell::new(None));
    let open_error_cb = open_error.clone();

    application().run(move |cx: &mut App| {
        preload_custom_fonts(cx);
        register_text_input_key_bindings(cx);

        let bounds = Bounds::centered(None, size(px(1040.0), px(700.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(860.0), px(580.0))),
            titlebar: Some(TitlebarOptions {
                title: Some(UI_WINDOW_TITLE.into()),
                appears_transparent: true,
                ..Default::default()
            }),
            focus: true,
            show: true,
            ..Default::default()
        };

        let task = cx.open_window(options, |window, cx| {
            cx.new(|cx| TridentUiView::new(window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(err) = task.await {
                *open_error_cb.borrow_mut() = Some(format!("图形界面启动失败: {err:#}"));
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });

    if let Some(err) = open_error.borrow_mut().take() {
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use gpui::{bounds, point, size};

    use super::theme::{resolve_dwrite_font, search_system_fonts, Palette, ThemeScale};
    use super::widgets::{fraction_to_u8, scrollbar_thumb_fractions, slider_fraction_from_x};
    use super::*;

    #[test]
    fn test_scrollbar_thumb_fractions_handles_fit_and_overflow() {
        assert_eq!(scrollbar_thumb_fractions(px(500.0), px(0.0), px(0.0)), None);
        let (top, height) = scrollbar_thumb_fractions(px(400.0), px(400.0), px(200.0)).unwrap();
        assert!((height - 0.5).abs() < 0.01);
        assert!((top - 0.25).abs() < 0.01);
    }

    #[test]
    fn test_text_input_key_bindings_parse_cleanly() {
        let bindings = super::text_input::build_text_input_key_bindings();
        assert!(!bindings.is_empty());
    }

    #[test]
    fn test_parse_hex_rejects_multibyte_utf8_without_panicking() {
        assert_eq!(parse_hex("#FF0A20"), Some([255, 10, 32]));
        assert_eq!(parse_hex("中文"), None);
        assert_eq!(parse_hex("#中文"), None);
        assert_eq!(parse_hex("12中3"), None);
    }

    #[test]
    fn test_slider_fraction_clamps_within_track_bounds() {
        let track = bounds(point(px(100.0), px(10.0)), size(px(200.0), px(12.0)));
        assert_eq!(slider_fraction_from_x(track, px(50.0)), 0.0);
        assert_eq!(slider_fraction_from_x(track, px(200.0)), 0.5);
        assert_eq!(slider_fraction_from_x(track, px(400.0)), 1.0);
        assert_eq!(fraction_to_u8(0.5, 0, 255), 128);
        assert_eq!(fraction_to_u8(1.0, 12, 22), 22);
    }

    #[test]
    fn test_resolve_dwrite_font_maps_and_falls_back_cleanly() {
        let fonts = vec![
            "Microsoft YaHei".to_string(),
            "DengXian".to_string(),
            "JetBrains Mono".to_string(),
        ];
        let (fam, weight) = resolve_dwrite_font("微软雅黑粗体", &fonts);
        assert_eq!(fam, "Microsoft YaHei");
        assert_eq!(weight, gpui::FontWeight::BOLD);

        let (custom_fam, custom_weight) = resolve_dwrite_font("jetbrains mono", &fonts);
        assert_eq!(custom_fam, "JetBrains Mono");
        assert_eq!(custom_weight, gpui::FontWeight::NORMAL);

        let matches = search_system_fonts("mono", &fonts, 4);
        assert_eq!(matches, vec!["JetBrains Mono".to_string()]);

        let scale = ThemeScale::new(
            UiTheme::System,
            WindowAppearance::Dark,
            "等线",
            28,
            &fonts,
        );
        assert_eq!(scale.base_px, 22.0);
        assert_eq!(scale.font_family.as_ref(), "DengXian");
        assert_eq!(
            Palette::for_theme(UiTheme::System, WindowAppearance::Light).bg_surface,
            Palette::light().bg_surface
        );
        assert_eq!(
            Palette::for_theme(UiTheme::System, WindowAppearance::Dark).bg_surface,
            Palette::dark().bg_surface
        );
        assert_eq!(
            Palette::for_theme(UiTheme::Light, WindowAppearance::Dark).bg_surface,
            Palette::light().bg_surface
        );
        assert_eq!(UiTheme::System.next(), UiTheme::Light);
        assert_eq!(UiTheme::Light.next(), UiTheme::Dark);
        assert_eq!(UiTheme::Dark.next(), UiTheme::System);
    }
}
