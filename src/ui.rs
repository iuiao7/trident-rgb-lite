//! GPU-accelerated Simplified Chinese GPUI window for TridentRGB Lite.
//!
//! Runs as an on-demand child process launched by the pure-Win32 `--tray` daemon
//! so closing the window releases 100% of GPU and UI memory while keeping tray
//! idle overhead near zero.

mod hex_input;
mod theme;
mod widgets;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    div, img, linear_color_stop, linear_gradient, point, prelude::*, px, size, App, Bounds,
    Context, Entity, Image, ImageFormat, MouseButton, MouseMoveEvent, Pixels, Point,
    ScrollHandle, Subscription, Task, TitlebarOptions, Window, WindowBounds, WindowControlArea,
    WindowOptions,
};
use gpui_platform::application;

use crate::app_state::{AppState, TargetDevice};
use crate::aura_usb::controller::{open_live_aura, AuraMainboardController, HidapiAuraTransport};
use crate::config::{AppConfig, PROFILE_COUNT};
use crate::ene::controller::{EneController, EneDeviceInfo};
use crate::ene::registers::{EneDirection, EneMode, VERIFIED_CHANNEL_ORDER};
use crate::hal::pawnio::PawnIoSmbus;
use crate::probe;
use crate::startup::{is_auto_start_enabled, set_auto_start};
use crate::tray::{notify_tray, UI_WINDOW_TITLE, WM_APP_EXIT};

use self::hex_input::{register_hex_input_key_bindings, HexInput, HexInputEvent};
use self::theme::{
    discover_available_fonts, preload_custom_fonts, rgb_to_hsla, Palette, ThemeScale,
};
use self::widgets::{
    fraction_to_u8, mobo_aura_visual, pill_button, ram_module_visual, slider_fraction_from_x,
    slider_row, status_badge, toggle_switch, vertical_scrollbar, PillTone, SliderSpec,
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
    hex_input: Entity<HexInput>,
    slider_bounds: SliderBounds,
    active_drag: Option<(ActiveSlider, Bounds<Pixels>)>,
    font_menu_open: bool,
    last_message: Option<String>,
    allow_exit_tray: bool,
    tray_exit_notified: bool,
    available_fonts: Vec<&'static str>,
    system_font_names: Vec<String>,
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
        let hex_input = cx.new(|cx| HexInput::new(first_color, cx));
        let hex_sub = cx.subscribe(&hex_input, |this, _, ev: &HexInputEvent, cx| {
            let HexInputEvent::ColorChanged(rgb) = *ev;
            this.apply_selected_color(rgb, false, cx);
        });
        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.reload_if_modified_externally(cx);
            }
        });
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
            slider_bounds: SliderBounds::default(),
            active_drag: None,
            font_menu_open: false,
            last_message: None,
            allow_exit_tray: false,
            tray_exit_notified: false,
            available_fonts,
            system_font_names,
            app_icon,
            main_scroll_handle: ScrollHandle::new(),
            mode_scroll_handle: ScrollHandle::new(),
            preview_task: None,
            _subscriptions: vec![hex_sub, activation_sub],
        }
    }

    fn theme_scale(&self) -> ThemeScale {
        ThemeScale::new(
            &self.state.draft.font_name,
            self.state.draft.font_size,
            &self.system_font_names,
        )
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
        self.hex_input.update(cx, |input, cx| input.sync_color(color, cx));
    }

    fn schedule_debounced_preview(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.state.mark_edited(now);
        // Cancel any earlier pending preview timer by dropping the old Task handle.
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
            self.hex_input.update(cx, |input, cx| input.sync_color(color, cx));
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

    fn render_titlebar(&self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .bg(Palette::bg_titlebar())
            .border_b_1()
            .border_color(Palette::border_subtle())
            // Top subtle RGB spectrum accent strip
            .child(
                div()
                    .h(px(2.0))
                    .w_full()
                    .window_control_area(WindowControlArea::Drag)
                    .bg(linear_gradient(
                        90.0,
                        linear_color_stop(Palette::accent(), 0.0),
                        linear_color_stop(Palette::purple_accent(), 1.0),
                    )),
            )
            .child(
                div()
                    .h(px(38.0))
                    .px(px(14.0))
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
                            .gap(px(10.0))
                            .window_control_area(WindowControlArea::Drag)
                            .child(img(self.app_icon.clone()).w(px(20.0)).h(px(20.0)))
                            .child(
                                div()
                                    .text_size(scale.base())
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(Palette::text_primary())
                                    .child("TridentRGB Lite"),
                            )
                            .child(
                                div()
                                    .px(px(7.0))
                                    .py(px(1.5))
                                    .rounded(px(4.0))
                                    .bg(Palette::accent_soft())
                                    .border_1()
                                    .border_color(Palette::accent_border())
                                    .text_size(scale.xs())
                                    .text_color(Palette::accent())
                                    .child("DDR5 & AURA"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("win-btn-min")
                                    .w(px(28.0))
                                    .h(px(24.0))
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(scale.sm())
                                    .text_color(Palette::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Palette::bg_control_hover()))
                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                        window.minimize_window();
                                    })
                                    .child("—"),
                            )
                            .child(
                                div()
                                    .id("win-btn-close")
                                    .w(px(28.0))
                                    .h(px(24.0))
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(scale.sm())
                                    .text_color(Palette::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(Palette::danger_soft()).text_color(Palette::danger())
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, _| {
                                            this.handle_window_closing();
                                            window.remove_window();
                                        }),
                                    )
                                    .child("✕"),
                            ),
                    ),
            )
    }

    fn render_top_bar(&self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let led_off = self.state.draft.led_off;
        let active_profile = self.state.draft.active_profile;
        let auto_start = self.state.draft.auto_start;
        let entity = cx.entity();

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(Palette::bg_card())
            .border_1()
            .border_color(Palette::border_subtle())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .children((0..PROFILE_COUNT).map(|idx| {
                                let selected = !led_off && active_profile == idx;
                                let view = entity.clone();
                                pill_button(
                                    format!("profile-{idx}"),
                                    format!("配置 {}", idx + 1),
                                    if selected {
                                        PillTone::Selected
                                    } else {
                                        PillTone::Normal
                                    },
                                    true,
                                    scale.sm(),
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
                            }))
                            .child(div().w(px(1.0)).h(px(18.0)).mx(px(4.0)).bg(Palette::border_subtle()))
                            .child({
                                let view = entity.clone();
                                pill_button(
                                    "led-off-btn",
                                    if led_off {
                                        "一键关灯 (已开启)"
                                    } else {
                                        "一键关灯 (LED OFF)"
                                    },
                                    if led_off {
                                        PillTone::DangerActive
                                    } else {
                                        PillTone::Danger
                                    },
                                    true,
                                    scale.sm(),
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
                    .child({
                        let view = entity;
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
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(status_badge(!self.sticks.is_empty(), self.hw_status.clone(), scale))
                    .child(status_badge(self.aura.is_some(), self.mobo_status.clone(), scale)),
            )
            .when(self.bus.is_none() || self.sticks.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(9.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(Palette::danger_soft())
                        .border_1()
                        .border_color(Palette::danger())
                        .text_size(scale.xs())
                        .text_color(Palette::danger())
                        .child(format!(
                            "⚠ 内存灯光通道未就绪（{}）。请确保以管理员权限从 dist 目录运行。",
                            self.hw_status
                        )),
                )
            })
    }

    fn render_device_bar(&self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let sync_sticks = self.state.active_profile().sync_sticks;
        let sync_mobo = self.state.active_profile().sync_mobo;
        let selected_target = self.state.selected_target;
        let entity = cx.entity();

        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(10.0))
            .bg(Palette::bg_card())
            .border_1()
            .border_color(Palette::border_subtle())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(14.0))
                    .child({
                        let view = entity.clone();
                        toggle_switch(
                            "toggle-sync-sticks",
                            "同步两条内存",
                            sync_sticks,
                            true,
                            scale,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let next = !this.state.active_profile().sync_sticks;
                                    this.state.set_sync_sticks(next);
                                    this.sync_hex_from_selected_led(cx);
                                    this.schedule_debounced_preview(cx);
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let view = entity.clone();
                        toggle_switch(
                            "toggle-sync-mobo",
                            "同步主板与 ARGB",
                            sync_mobo,
                            true,
                            scale,
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let next = !this.state.active_profile().sync_mobo;
                                    this.state.set_sync_mobo(next);
                                    this.sync_hex_from_selected_led(cx);
                                    this.schedule_debounced_preview(cx);
                                    cx.notify();
                                });
                            },
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .children(["内存条 1 (左)", "内存条 2 (右)"].into_iter().enumerate().map(
                        |(idx, title)| {
                            let enabled = !sync_sticks || idx == 0;
                            let selected = selected_target == TargetDevice::Stick(idx)
                                || (sync_sticks
                                    && idx == 0
                                    && matches!(selected_target, TargetDevice::Stick(_)));
                            let view = entity.clone();
                            pill_button(
                                format!("target-stick-{idx}"),
                                title,
                                if selected {
                                    PillTone::Selected
                                } else {
                                    PillTone::Normal
                                },
                                enabled,
                                scale.sm(),
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.state.selected_stick = idx;
                                        this.state.selected_target = TargetDevice::Stick(idx);
                                        this.sync_hex_from_selected_led(cx);
                                        cx.notify();
                                    });
                                },
                            )
                        },
                    ))
                    .child({
                        let view = entity;
                        let selected = selected_target == TargetDevice::Motherboard;
                        pill_button(
                            "target-mobo",
                            "主板 & ARGB",
                            if selected {
                                PillTone::Selected
                            } else {
                                PillTone::Normal
                            },
                            !sync_mobo,
                            scale.sm(),
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.state.selected_target = TargetDevice::Motherboard;
                                    this.selected_led = 0;
                                    this.sync_hex_from_selected_led(cx);
                                    cx.notify();
                                });
                            },
                        )
                    }),
            )
    }

    fn render_mode_list(&self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let is_mobo = self.state.selected_target == TargetDevice::Motherboard;
        let supports_mode_14 = !is_mobo
            && self
                .sticks
                .get(self.state.selected_stick)
                .map(|s| s.supports_mode_14)
                .unwrap_or(false);
        let current_mode = self.state.effective_selected_config().mode;
        let entity = cx.entity();

        div()
            .w(px(236.0))
            .min_h_0()
            .max_h(px(360.0))
            .flex()
            .flex_col()
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(Palette::bg_card())
            .border_1()
            .border_color(Palette::border_subtle())
            .child(
                div()
                    .pb(px(6.0))
                    .mb(px(6.0))
                    .border_b_1()
                    .border_color(Palette::border_subtle())
                    .text_size(scale.heading())
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(Palette::text_primary())
                    .child("灯光效果"),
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
                            .gap(px(4.0))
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
                                    .justify_between()
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .bg(if selected {
                                        Palette::accent_soft()
                                    } else {
                                        Palette::bg_card_inner()
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border_subtle()
                                    })
                                    .hover(|s| {
                                        if selected {
                                            s
                                        } else {
                                            s.bg(Palette::bg_control_hover())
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
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .w(px(3.0))
                                                    .h(px(14.0))
                                                    .rounded_full()
                                                    .bg(if selected {
                                                        Palette::accent()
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
                                                        Palette::text_primary()
                                                    } else {
                                                        Palette::text_secondary()
                                                    })
                                                    .child(mode.label_zh()),
                                            ),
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
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.active_drag = Some((ActiveSlider::ModeScroll, bounds));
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

    fn render_color_editor(&mut self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let is_mobo = self.state.selected_target == TargetDevice::Motherboard;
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

        // Keep HexInput typography synced with current font settings and enabled state.
        let hex_enabled = custom_colors;
        let hex_size = scale.sm();
        let hex_font = scale.font_family.clone();
        self.hex_input.update(cx, |input, _| {
            input.configure(hex_enabled, hex_size, hex_font);
        });

        let entity = cx.entity();
        let ui_speed = 5u8.saturating_sub(active.speed.min(4)).clamp(1, 5);

        let rgb_channels = [
            ("红 (R)", 0usize, gpui::rgb(0xFF4B5C).into()),
            ("绿 (G)", 1usize, gpui::rgb(0x36DF7B).into()),
            ("蓝 (B)", 2usize, gpui::rgb(0x34A8FF).into()),
        ];

        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(11.0))
            .rounded(px(10.0))
            .bg(Palette::bg_card())
            .border_1()
            .border_color(Palette::border_subtle())
            // Section Header + sync all LEDs toggle
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pb(px(6.0))
                    .border_b_1()
                    .border_color(Palette::border_subtle())
                    .child(
                        div()
                            .text_size(scale.heading())
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(Palette::text_primary())
                            .child(if is_mobo { "主板与 ARGB 颜色" } else { "灯珠与颜色" }),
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
            // Visual RAM stick / Motherboard Aura preview
            .child(if is_mobo {
                mobo_aura_visual(color, led_off, scale)
            } else {
                let view = entity.clone();
                ram_module_visual(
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
            // RGB Sliders card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(11.0))
                    .rounded(px(8.0))
                    .bg(Palette::bg_card_inner())
                    .border_1()
                    .border_color(Palette::border_subtle())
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
                                track_gradient: Some((gpui::rgb(0x161B26).into(), fill_hsla)),
                                enabled: custom_colors,
                                scale,
                                bounds_slot: self.slider_bounds.rgb[ch_idx].clone(),
                            },
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    let target = ActiveSlider::Rgb(ch_idx);
                                    this.active_drag = Some((target, bounds));
                                    this.apply_slider_position(target, bounds, ev.position, cx);
                                });
                            },
                        )
                    }))
                    // HEX input + live swatch + quick preset swatches
                    .child(
                        div()
                            .pt(px(4.0))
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
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(scale.sm())
                                            .text_color(Palette::text_secondary())
                                            .child("HEX 色值:"),
                                    )
                                    .child(
                                        div()
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .bg(rgb_to_hsla(color))
                                            .border_1()
                                            .border_color(Palette::border_strong()),
                                    )
                                    .child(self.hex_input.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .children(QUICK_SWATCHES.iter().enumerate().map(
                                        |(idx, &(_name, sw))| {
                                            let view = entity.clone();
                                            let active_swatch = color == sw;
                                            div()
                                                .id(("swatch", idx))
                                                .w(px(22.0))
                                                .h(px(22.0))
                                                .rounded(px(5.0))
                                                .bg(rgb_to_hsla(sw))
                                                .border_2()
                                                .border_color(if active_swatch {
                                                    gpui::white().into()
                                                } else {
                                                    Palette::border_strong()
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
                                                .when(!custom_colors, |d| d.opacity(0.42))
                                        },
                                    )),
                            ),
                    ),
            )
            // Brightness, Speed, Direction parameters card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(11.0))
                    .rounded(px(8.0))
                    .bg(Palette::bg_card_inner())
                    .border_1()
                    .border_color(Palette::border_subtle())
                    .child({
                        let view = entity.clone();
                        slider_row(
                            SliderSpec {
                                id: "slider-brightness",
                                label: "亮度 (%)",
                                value_text: format!("{}%", active.brightness),
                                fraction: f32::from(active.brightness.min(100)) / 100.0,
                                fill_color: Palette::accent(),
                                track_gradient: None,
                                enabled: custom_colors,
                                scale,
                                bounds_slot: self.slider_bounds.brightness.clone(),
                            },
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.active_drag = Some((ActiveSlider::Brightness, bounds));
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
                                .text_color(Palette::text_muted())
                                .child("当前为内存内置预设灯效，亮度由硬件固定"),
                        )
                    })
                    .child({
                        let view = entity.clone();
                        let speed_enabled = !is_mobo && active.mode.uses_speed();
                        slider_row(
                            SliderSpec {
                                id: "slider-speed",
                                label: "速度",
                                value_text: format!("{ui_speed} / 5"),
                                fraction: f32::from(ui_speed - 1) / 4.0,
                                fill_color: Palette::purple_accent(),
                                track_gradient: None,
                                enabled: speed_enabled,
                                scale,
                                bounds_slot: self.slider_bounds.speed.clone(),
                            },
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.active_drag = Some((ActiveSlider::Speed, bounds));
                                    this.apply_slider_position(
                                        ActiveSlider::Speed,
                                        bounds,
                                        ev.position,
                                        cx,
                                    );
                                });
                            },
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .when(is_mobo || !active.mode.uses_direction(), |d| d.opacity(0.42))
                            .child(
                                div()
                                    .w(px(78.0))
                                    .text_size(scale.sm())
                                    .text_color(Palette::text_secondary())
                                    .child("方向"),
                            )
                            .child({
                                let view = entity.clone();
                                let enabled = !is_mobo && active.mode.uses_direction();
                                pill_button(
                                    "dir-forward",
                                    "默认",
                                    if active.direction == EneDirection::Forward {
                                        PillTone::Selected
                                    } else {
                                        PillTone::Normal
                                    },
                                    enabled,
                                    scale.sm(),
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
                                let enabled = !is_mobo && active.mode.uses_direction();
                                pill_button(
                                    "dir-reverse",
                                    "反方向",
                                    if active.direction == EneDirection::Reverse {
                                        PillTone::Selected
                                    } else {
                                        PillTone::Normal
                                    },
                                    enabled,
                                    scale.sm(),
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
            )
    }

    fn render_footer(&self, scale: &ThemeScale, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let apply_label = if self.state.dirty {
            "应用并保存 *"
        } else {
            "应用并保存"
        };
        let min_to_tray = self.state.draft.minimize_to_tray_on_close;
        let exit_after = self.state.draft.startup_exit_after_apply;
        let current_font = self.state.draft.font_name.clone();
        let font_size = self.state.draft.font_size;

        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(Palette::bg_card())
            .border_1()
            .border_color(Palette::border_subtle())
            // Primary action buttons row
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child({
                                let view = entity.clone();
                                pill_button(
                                    "btn-apply-save",
                                    apply_label,
                                    PillTone::Primary,
                                    true,
                                    scale.sm(),
                                    move |_, cx| {
                                        view.update(cx, |this, cx| this.save_and_apply(cx));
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
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.state.reset();
                                            this.sync_hex_from_selected_led(cx);
                                            this.push_preview_to_hardware();
                                            this.last_message =
                                                Some("已撤销未保存的修改".to_string());
                                            cx.notify();
                                        });
                                    },
                                )
                            })
                            .child({
                                let view = entity.clone();
                                pill_button(
                                    "btn-rainbow",
                                    "恢复默认彩虹",
                                    PillTone::Normal,
                                    true,
                                    scale.sm(),
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.state.restore_default_rainbow();
                                            this.sync_hex_from_selected_led(cx);
                                            this.push_preview_to_hardware();
                                            cx.notify();
                                        });
                                    },
                                )
                            }),
                    )
                    .child({
                        let view = entity.clone();
                        pill_button(
                            "btn-exit-all",
                            "退出整个软件",
                            PillTone::Danger,
                            true,
                            scale.sm(),
                            move |window, cx| {
                                view.update(cx, |this, _| this.exit_entire_app(window));
                            },
                        )
                    }),
            )
            // Tray & startup behavior toggles row
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(16.0))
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
                            "开机应用后自动退出 (0 MB 常驻，不监听睡眠唤醒)",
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
                    }),
            )
            // Font family dropdown trigger & live font size slider row
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(scale.sm())
                                    .text_color(Palette::text_secondary())
                                    .child("界面字体:"),
                            )
                            .child(
                                div()
                                    .id("font-dropdown-btn")
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(Palette::bg_control())
                                    .border_1()
                                    .border_color(if self.font_menu_open {
                                        Palette::accent()
                                    } else {
                                        Palette::border_strong()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Palette::bg_control_hover()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.font_menu_open = !this.font_menu_open;
                                            cx.notify();
                                        }),
                                    )
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(scale.sm())
                                            .text_color(Palette::text_primary())
                                            .child(current_font.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(scale.xs())
                                            .text_color(Palette::text_muted())
                                            .child(if self.font_menu_open { "▲" } else { "▼" }),
                                    ),
                            ),
                    )
                    .child(div().flex_1().child({
                        let view = entity.clone();
                        slider_row(
                            SliderSpec {
                                id: "slider-font-size",
                                label: "字号",
                                value_text: format!("{font_size} pt"),
                                fraction: f32::from(font_size.clamp(12, 22) - 12) / 10.0,
                                fill_color: Palette::accent(),
                                track_gradient: None,
                                enabled: true,
                                scale,
                                bounds_slot: self.slider_bounds.font_size.clone(),
                            },
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.active_drag = Some((ActiveSlider::FontSize, bounds));
                                    this.apply_slider_position(
                                        ActiveSlider::FontSize,
                                        bounds,
                                        ev.position,
                                        cx,
                                    );
                                });
                            },
                        )
                    })),
            )
            // Floating font preset menu above the font button when opened
            .when(self.font_menu_open, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(86.0))
                        .bottom(px(44.0))
                        .w(px(164.0))
                        .p(px(6.0))
                        .rounded(px(8.0))
                        .bg(Palette::bg_card_inner())
                        .border_1()
                        .border_color(Palette::border_strong())
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .children(self.available_fonts.iter().enumerate().map(|(idx, &name)| {
                            let selected = name == current_font;
                            let view = entity.clone();
                            div()
                                .id(("font-option", idx))
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .bg(if selected {
                                    Palette::accent_soft()
                                } else {
                                    gpui::transparent_black()
                                })
                                .hover(|s| s.bg(Palette::bg_control_hover()))
                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.save_global_flags(|c| c.font_name = name.to_string());
                                        this.font_menu_open = false;
                                        cx.notify();
                                    });
                                })
                                .text_size(scale.sm())
                                .text_color(if selected {
                                    Palette::accent()
                                } else {
                                    Palette::text_primary()
                                })
                                .child(name)
                        })),
                )
            })
            .when_some(self.last_message.clone(), |d, msg| {
                d.child(
                    div()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(Palette::accent_soft())
                        .border_1()
                        .border_color(Palette::accent_border())
                        .text_size(scale.xs())
                        .text_color(Palette::text_primary())
                        .child(msg),
                )
            })
    }
}

impl Render for TridentUiView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = self.theme_scale();

        div()
            .id("trident-root")
            .size_full()
            .flex()
            .flex_col()
            .bg(Palette::bg_window())
            .font_family(scale.font_family.clone())
            .font_weight(scale.font_weight)
            .text_color(Palette::text_primary())
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if let Some((slider, bounds)) = this.active_drag {
                    this.apply_slider_position(slider, bounds, ev.position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.active_drag = None;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.active_drag = None;
                }),
            )
            .child(self.render_titlebar(&scale, cx))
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
                            .gap(px(8.0))
                            .p(px(10.0))
                            .child(self.render_top_bar(&scale, cx))
                            .child(self.render_device_bar(&scale, cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_stretch()
                                    .gap(px(8.0))
                                    .child(self.render_mode_list(&scale, cx))
                                    .child(self.render_color_editor(&scale, cx)),
                            )
                            .child(self.render_footer(&scale, cx)),
                    )
                    .child({
                        let view = cx.entity();
                        vertical_scrollbar(
                            "main-scrollbar",
                            self.main_scroll_handle.clone(),
                            self.slider_bounds.main_scroll.clone(),
                            move |ev, bounds, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.active_drag = Some((ActiveSlider::MainScroll, bounds));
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
        register_hex_input_key_bindings(cx);

        let bounds = Bounds::centered(None, size(px(960.0), px(740.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(800.0), px(540.0))),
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

    use super::theme::{resolve_dwrite_font, ThemeScale};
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
    fn test_hex_input_key_bindings_parse_cleanly() {
        let bindings = super::hex_input::build_hex_input_key_bindings();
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
        let fonts = vec!["Microsoft YaHei".to_string(), "DengXian".to_string()];
        let (fam, weight) = resolve_dwrite_font("微软雅黑粗体", &fonts);
        assert_eq!(fam, "Microsoft YaHei");
        assert_eq!(weight, gpui::FontWeight::BOLD);

        let scale = ThemeScale::new("等线", 28, &fonts);
        assert_eq!(scale.base_px, 22.0);
        assert_eq!(scale.font_family.as_ref(), "DengXian");
    }
}
