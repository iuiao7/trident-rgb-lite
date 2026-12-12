//! Lightweight Simplified Chinese `eframe`/`egui` window for TridentRGB Lite.
//!
//! Designed to run on demand when opened from the user or tray icon, freeing all
//! GPU/UI memory completely when closed/minimized back to the pure-Win32 tray.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, RichText, TextStyle, Vec2};

use crate::app_state::{AppState, TargetDevice};
use crate::aura_usb::controller::{open_live_aura, AuraMainboardController, HidapiAuraTransport};
use crate::config::{AppConfig, PROFILE_COUNT};
use crate::ene::controller::{EneController, EneDeviceInfo};
use crate::ene::registers::{EneDirection, EneMode, VERIFIED_CHANNEL_ORDER};
use crate::hal::pawnio::PawnIoSmbus;
use crate::probe;
use crate::startup::{is_auto_start_enabled, set_auto_start};
use crate::tray::{notify_tray, UI_WINDOW_TITLE, WM_APP_EXIT};

const QUICK_SWATCHES: &[(&str, [u8; 3])] = &[
    ("纯白", [255, 255, 255]),
    ("冰蓝", [0, 180, 255]),
    ("炽红", [255, 40, 40]),
    ("翠绿", [30, 235, 90]),
    ("极光紫", [170, 60, 255]),
    ("暖金", [255, 175, 25]),
    ("珊瑚粉", [255, 70, 150]),
];

const FONT_CANDIDATES: &[(&str, &str)] = &[
    ("微软雅黑", r"C:\Windows\Fonts\msyh.ttc"),
    ("微软雅黑粗体", r"C:\Windows\Fonts\msyhbd.ttc"),
    ("等线", r"C:\Windows\Fonts\Deng.ttf"),
    ("黑体", r"C:\Windows\Fonts\simhei.ttf"),
    ("楷体", r"C:\Windows\Fonts\simkai.ttf"),
    ("宋体", r"C:\Windows\Fonts\simsun.ttc"),
    ("思源黑体", r"C:\Windows\Fonts\Noto Sans SC (TrueType).otf"),
];

const APP_ICON_64_RGBA: &[u8] = include_bytes!("../assets/app_icon_64.rgba");

struct TridentUiApp {
    state: AppState,
    config_path: std::path::PathBuf,
    last_config_mtime: Option<SystemTime>,
    bus: Option<PawnIoSmbus>,
    sticks: Vec<EneDeviceInfo>,
    hw_status: String,
    aura: Option<AuraMainboardController<HidapiAuraTransport>>,
    mobo_status: String,
    selected_led: usize,
    hex_input: String,
    last_message: Option<String>,
    allow_exit_tray: bool,
    applied_font_name: String,
    applied_font_size: u8,
    available_fonts: Vec<(&'static str, &'static str)>,
}

impl TridentUiApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(22, 24, 30);
        visuals.window_fill = Color32::from_rgb(28, 31, 38);
        cc.egui_ctx.set_visuals(visuals);

        let config_path = AppConfig::default_path();
        let last_config_mtime = std::fs::metadata(&config_path)
            .and_then(|m| m.modified())
            .ok();
        let mut cfg = AppConfig::load_or_default(&config_path);
        cfg.auto_start = is_auto_start_enabled();
        let available_fonts = discover_available_fonts();
        let font_name = cfg.font_name.clone();
        let font_size = cfg.font_size;
        install_chinese_font(&cc.egui_ctx, &font_name, &available_fonts);
        apply_font_size(&cc.egui_ctx, font_size);

        let state = AppState::new(cfg);

        let (bus, sticks, hw_status) = match probe::open_live_bus(None) {
            Ok(mut b) => match probe::discover_live_sticks(&mut b) {
                Ok(found) if found.is_empty() => (
                    Some(b),
                    found,
                    "PawnIO 已连接，但未检测到芝奇 DDR5 ENE 灯光控制器".to_string(),
                ),
                Ok(found) => {
                    let addrs: Vec<String> = found.iter().map(|s| format!("0x{:02X}", s.addr)).collect();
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
        let hex_input = format_hex(first_color);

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
            last_message: None,
            allow_exit_tray: false,
            applied_font_name: font_name,
            applied_font_size: font_size,
            available_fonts,
        }
    }

    fn reload_if_modified_externally(&mut self) {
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
        self.sync_hex_from_selected_led();
    }

    fn sync_hex_from_selected_led(&mut self) {
        let stick = self.state.effective_selected_config();
        let c = stick.colors.get(self.selected_led).copied().unwrap_or(stick.colors[0]);
        self.hex_input = format_hex(c);
    }

    fn push_preview_to_hardware(&mut self) {
        let mut errors = Vec::new();
        if let Some(ref mut bus) = self.bus {
            for (idx, stick) in self.sticks.iter().enumerate() {
                let cmd = self.state.build_apply_command(idx);
                if let Err(e) = EneController::apply_stick(bus, stick, &cmd, VERIFIED_CHANNEL_ORDER) {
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

    fn save_and_apply(&mut self) {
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

    fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for idx in 0..PROFILE_COUNT {
                let selected = !self.state.draft.led_off && self.state.draft.active_profile == idx;
                let label = format!("配置 {}", idx + 1);
                if ui.selectable_label(selected, RichText::new(label).strong()).clicked() {
                    self.state.select_profile(idx);
                    self.sync_hex_from_selected_led();
                    self.save_global_flags(|c| {
                        c.active_profile = idx;
                        c.led_off = false;
                    });
                    self.push_preview_to_hardware();
                }
            }

            ui.separator();

            let off_text = if self.state.draft.led_off {
                RichText::new("一键关灯 (已开启)").color(Color32::from_rgb(255, 110, 110)).strong()
            } else {
                RichText::new("一键关灯 (LED OFF)")
            };
            if ui.selectable_label(self.state.draft.led_off, off_text).clicked() {
                self.state.toggle_led_off();
                let led_off = self.state.draft.led_off;
                self.save_global_flags(|c| c.led_off = led_off);
                self.push_preview_to_hardware();
            }

            ui.separator();

            let mut auto_start = self.state.draft.auto_start;
            if ui.checkbox(&mut auto_start, "开机自启").changed() {
                if let Ok(exe) = std::env::current_exe() {
                    match set_auto_start(auto_start, &exe) {
                        Ok(()) => {
                            self.save_global_flags(|c| c.auto_start = auto_start);
                        }
                        Err(e) => {
                            self.last_message = Some(e);
                        }
                    }
                }
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let ram_dot = if self.sticks.is_empty() {
                Color32::from_rgb(235, 140, 60)
            } else {
                Color32::from_rgb(80, 215, 130)
            };
            ui.colored_label(ram_dot, "●");
            ui.label(RichText::new(&self.hw_status).small());

            ui.separator();

            let mobo_dot = if self.aura.is_some() {
                Color32::from_rgb(80, 215, 130)
            } else {
                Color32::from_rgb(235, 140, 60)
            };
            ui.colored_label(mobo_dot, "●");
            ui.label(RichText::new(&self.mobo_status).small());
        });
    }

    fn render_stick_selector(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let mut sync = self.state.active_profile().sync_sticks;
            if ui.checkbox(&mut sync, "同步两条内存").changed() {
                self.state.set_sync_sticks(sync);
                self.sync_hex_from_selected_led();
                self.state.mark_edited(Instant::now());
            }

            let mut sync_mobo = self.state.active_profile().sync_mobo;
            if ui.checkbox(&mut sync_mobo, "同步主板与 ARGB").changed() {
                self.state.set_sync_mobo(sync_mobo);
                self.sync_hex_from_selected_led();
                self.state.mark_edited(Instant::now());
            }

            ui.separator();

            let stick_labels = ["内存条 1 (左)", "内存条 2 (右)"];
            for (idx, title) in stick_labels.iter().enumerate() {
                let enabled = !sync || idx == 0;
                ui.add_enabled_ui(enabled, |ui| {
                    let selected = self.state.selected_target == TargetDevice::Stick(idx)
                        || (sync && idx == 0 && matches!(self.state.selected_target, TargetDevice::Stick(_)));
                    if ui.selectable_label(selected, *title).clicked() {
                        self.state.selected_stick = idx;
                        self.state.selected_target = TargetDevice::Stick(idx);
                        self.sync_hex_from_selected_led();
                    }
                });
            }

            ui.add_enabled_ui(!sync_mobo, |ui| {
                let selected = self.state.selected_target == TargetDevice::Motherboard;
                if ui.selectable_label(selected, "主板 & ARGB").clicked() {
                    self.state.selected_target = TargetDevice::Motherboard;
                    self.selected_led = 0;
                    self.sync_hex_from_selected_led();
                }
            });
        });
    }

    fn render_controls(&mut self, ui: &mut egui::Ui) {
        let is_mobo = self.state.selected_target == TargetDevice::Motherboard;
        let supports_mode_14 = !is_mobo
            && self
                .sticks
                .get(self.state.selected_stick)
                .map(|s| s.supports_mode_14)
                .unwrap_or(false);

        ui.columns(2, |cols| {
            // Left column: lighting mode list
            cols[0].group(|ui| {
                ui.heading("灯光效果");
                ui.add_space(4.0);
                let current_mode = self.state.effective_selected_config().mode;
                egui::ScrollArea::vertical().max_height(310.0).show(ui, |ui| {
                    for &mode in EneMode::ALL_UI_MODES {
                        if mode == EneMode::DoubleFade && !supports_mode_14 {
                            continue;
                        }
                        if is_mobo && mode == EneMode::Direct {
                            continue;
                        }
                        if ui
                            .selectable_label(current_mode == mode, mode.label_zh())
                            .clicked()
                        {
                            self.state.draft.led_off = false;
                            self.state.active_stick_mut().mode = mode;
                            self.state.mark_edited(Instant::now());
                        }
                    }
                });
            });

            // Right column: LED strip + color + speed/brightness/direction
            cols[1].group(|ui| {
                let led_count = if is_mobo {
                    1
                } else {
                    self.sticks
                        .get(self.state.selected_stick)
                        .map(|s| s.led_count as usize)
                        .unwrap_or(8)
                };

                let active = self.state.effective_selected_config().clone();

                ui.heading(if is_mobo { "主板与 ARGB 颜色" } else { "灯珠与颜色" });
                ui.add_space(4.0);

                if is_mobo {
                    ui.label(
                        RichText::new("统一设置主板板载灯区与机箱 ARGB 接口")
                            .small()
                            .color(Color32::from_gray(165)),
                    );
                } else {
                    // Interactive LED strip preview
                    ui.horizontal_wrapped(|ui| {
                        for led in 0..led_count {
                            let [r, g, b] = active.colors.get(led).copied().unwrap_or([0, 180, 255]);
                            let is_sel = active.sync_leds_to_first || self.selected_led == led;
                            let btn = egui::Button::new(format!("{}", led + 1))
                                .fill(Color32::from_rgb(r, g, b))
                                .stroke(if is_sel {
                                    egui::Stroke::new(2.0, Color32::WHITE)
                                } else {
                                    egui::Stroke::new(1.0, Color32::from_gray(70))
                                })
                                .min_size(Vec2::new(30.0, 26.0));
                            if ui.add(btn).clicked() {
                                self.selected_led = led;
                                self.sync_hex_from_selected_led();
                            }
                        }
                    });

                    let mut sync_leds = active.sync_leds_to_first;
                    if ui.checkbox(&mut sync_leds, "同步所有灯珠").changed() {
                        let s = self.state.active_stick_mut();
                        s.sync_leds_to_first = sync_leds;
                        if sync_leds {
                            let c = s.colors.get(self.selected_led).copied().unwrap_or(s.colors[0]);
                            s.colors.fill(c);
                        }
                        self.state.mark_edited(Instant::now());
                    }
                }

                ui.separator();

                let mut color = active
                    .colors
                    .get(self.selected_led)
                    .copied()
                    .unwrap_or(active.colors[0]);
                let mut color_changed = false;

                ui.add_enabled_ui(active.mode.uses_custom_colors(), |ui| {
                    let mut r = color[0];
                    let mut g = color[1];
                    let mut b = color[2];
                    color_changed |= ui.add(egui::Slider::new(&mut r, 0..=255).text("红 (R)")).changed();
                    color_changed |= ui.add(egui::Slider::new(&mut g, 0..=255).text("绿 (G)")).changed();
                    color_changed |= ui.add(egui::Slider::new(&mut b, 0..=255).text("蓝 (B)")).changed();
                    if color_changed {
                        color = [r, g, b];
                        self.hex_input = format_hex(color);
                    }

                    ui.horizontal(|ui| {
                        ui.label("HEX 色值:");
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.hex_input)
                                .desired_width(72.0)
                                .char_limit(7),
                        );
                        if resp.changed() {
                            if let Some(parsed) = parse_hex(&self.hex_input) {
                                color = parsed;
                                color_changed = true;
                            }
                        }
                    });

                    ui.horizontal_wrapped(|ui| {
                        for &(name, sw) in QUICK_SWATCHES {
                            let btn = egui::Button::new("")
                                .fill(Color32::from_rgb(sw[0], sw[1], sw[2]))
                                .min_size(Vec2::new(22.0, 20.0));
                            if ui.add(btn).on_hover_text(name).clicked() {
                                color = sw;
                                self.hex_input = format_hex(color);
                                color_changed = true;
                            }
                        }
                    });
                });

                if color_changed {
                    self.state.draft.led_off = false;
                    let led_idx = self.selected_led;
                    let s = self.state.active_stick_mut();
                    if s.sync_leds_to_first {
                        s.colors.fill(color);
                    } else if led_idx < s.colors.len() {
                        s.colors[led_idx] = color;
                    }
                    self.state.mark_edited(Instant::now());
                }

                ui.separator();

                ui.add_enabled_ui(active.mode.uses_custom_colors(), |ui| {
                    let mut brightness = active.brightness;
                    if ui
                        .add(egui::Slider::new(&mut brightness, 0..=100).text("亮度 (%)"))
                        .changed()
                    {
                        self.state.active_stick_mut().brightness = brightness;
                        self.state.mark_edited(Instant::now());
                    }
                });
                if !active.mode.uses_custom_colors() {
                    ui.label(
                        RichText::new("当前为内存内置预设灯效，亮度由硬件固定")
                            .small()
                            .color(Color32::from_gray(145)),
                    );
                }

                ui.add_enabled_ui(!is_mobo && active.mode.uses_speed(), |ui| {
                    // UI displays 1 (慢) .. 5 (快), mapped to ENE register 4 .. 0.
                    let mut ui_speed = 5u8.saturating_sub(active.speed.min(4)).clamp(1, 5);
                    if ui.add(egui::Slider::new(&mut ui_speed, 1..=5).text("速度")).changed() {
                        self.state.active_stick_mut().speed = 5u8.saturating_sub(ui_speed);
                        self.state.mark_edited(Instant::now());
                    }
                });

                ui.add_enabled_ui(!is_mobo && active.mode.uses_direction(), |ui| {
                    ui.horizontal(|ui| {
                        ui.label("方向:");
                        let mut dir = active.direction;
                        if ui
                            .selectable_label(dir == EneDirection::Forward, "默认")
                            .clicked()
                        {
                            dir = EneDirection::Forward;
                            self.state.active_stick_mut().direction = dir;
                            self.state.mark_edited(Instant::now());
                        }
                        if ui
                            .selectable_label(dir == EneDirection::Reverse, "反方向")
                            .clicked()
                        {
                            dir = EneDirection::Reverse;
                            self.state.active_stick_mut().direction = dir;
                            self.state.mark_edited(Instant::now());
                        }
                    });
                });
            });
        });
    }

    fn render_bottom_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            let apply_label = if self.state.dirty { "应用并保存 *" } else { "应用并保存" };
            if ui.button(RichText::new(apply_label).strong()).clicked() {
                self.save_and_apply();
            }
            if ui.button("重置").clicked() {
                self.state.reset();
                self.sync_hex_from_selected_led();
                self.push_preview_to_hardware();
                self.last_message = Some("已撤销未保存的修改".to_string());
            }
            if ui.button("恢复默认彩虹").clicked() {
                self.state.restore_default_rainbow();
                self.sync_hex_from_selected_led();
                self.push_preview_to_hardware();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("退出整个软件").clicked() {
                    self.allow_exit_tray = true;
                    notify_tray(WM_APP_EXIT);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let mut min_to_tray = self.state.draft.minimize_to_tray_on_close;
            if ui
                .checkbox(&mut min_to_tray, "关闭窗口时最小化到托盘")
                .changed()
            {
                self.save_global_flags(|c| c.minimize_to_tray_on_close = min_to_tray);
            }
            let mut exit_after = self.state.draft.startup_exit_after_apply;
            if ui
                .checkbox(
                    &mut exit_after,
                    "开机应用后自动退出 (0 MB 常驻，不监听睡眠唤醒)",
                )
                .changed()
            {
                self.save_global_flags(|c| c.startup_exit_after_apply = exit_after);
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("界面字体:");
            let current_font = self.state.draft.font_name.clone();
            let mut chosen_font = current_font.clone();
            egui::ComboBox::from_id_salt("ui_font_combo")
                .selected_text(&current_font)
                .show_ui(ui, |ui| {
                    for &(name, _) in &self.available_fonts {
                        ui.selectable_value(&mut chosen_font, name.to_string(), name);
                    }
                });
            if chosen_font != current_font {
                let save_name = chosen_font.clone();
                self.save_global_flags(|c| c.font_name = save_name.clone());
            }

            ui.separator();

            let mut font_size = self.state.draft.font_size;
            if ui
                .add(egui::Slider::new(&mut font_size, 12..=22).text("字号"))
                .changed()
            {
                self.save_global_flags(|c| c.font_size = font_size);
            }
        });

        if let Some(ref msg) = self.last_message {
            ui.label(RichText::new(msg).small().color(Color32::from_rgb(180, 210, 255)));
        }
    }
}

impl eframe::App for TridentUiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.focused) {
            self.reload_if_modified_externally();
        }

        if self.state.draft.font_name != self.applied_font_name {
            self.applied_font_name = self.state.draft.font_name.clone();
            install_chinese_font(ctx, &self.applied_font_name, &self.available_fonts);
        }
        if self.state.draft.font_size != self.applied_font_size {
            self.applied_font_size = self.state.draft.font_size;
            apply_font_size(ctx, self.applied_font_size);
        }

        let now = Instant::now();
        if self.state.take_due_preview(now) {
            self.push_preview_to_hardware();
        }
        if let Some(deadline) = self.state.debounce_deadline {
            ctx.request_repaint_after(deadline.saturating_duration_since(now) + Duration::from_millis(5));
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_exit_tray {
            if !self.state.draft.minimize_to_tray_on_close {
                notify_tray(WM_APP_EXIT);
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            self.render_top_bar(ui);
            ui.separator();
            self.render_stick_selector(ui);
            ui.add_space(6.0);
            self.render_controls(ui);
            ui.separator();
            self.render_bottom_bar(ui, ctx);
        });
    }
}

fn discover_available_fonts() -> Vec<(&'static str, &'static str)> {
    FONT_CANDIDATES
        .iter()
        .copied()
        .filter(|(_, path)| Path::new(path).is_file())
        .collect()
}

fn install_chinese_font(
    ctx: &egui::Context,
    preferred_name: &str,
    available: &[(&'static str, &'static str)],
) {
    let preferred_path = available
        .iter()
        .find(|(name, _)| *name == preferred_name)
        .map(|(_, path)| *path)
        .or_else(|| available.first().map(|(_, path)| *path));

    if let Some(path) = preferred_path {
        if let Ok(bytes) = std::fs::read(path) {
            let mut defs = FontDefinitions::default();
            defs.font_data
                .insert("zh_ui".to_owned(), FontData::from_owned(bytes).into());
            defs.families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "zh_ui".to_owned());
            defs.families
                .entry(FontFamily::Monospace)
                .or_default()
                .push("zh_ui".to_owned());
            ctx.set_fonts(defs);
            return;
        }
    }
}

fn apply_font_size(ctx: &egui::Context, font_size: u8) {
    let base = (font_size.clamp(12, 22)) as f32;
    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new((base - 2.5).max(10.0), FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Body,
        FontId::new(base, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(base, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new((base - 0.5).max(11.0), FontFamily::Monospace),
    );
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(base + 3.0, FontFamily::Proportional),
    );
    ctx.set_style(style);
}

fn format_hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_hex_rejects_multibyte_utf8_without_panicking() {
        assert_eq!(parse_hex("#FF0A20"), Some([255, 10, 32]));
        assert_eq!(parse_hex("中文"), None);
        assert_eq!(parse_hex("#中文"), None);
        assert_eq!(parse_hex("12中3"), None);
    }
}

/// Launches the on-demand Chinese configuration window.
pub fn run_ui_window() -> Result<(), String> {
    let icon = egui::IconData {
        rgba: APP_ICON_64_RGBA.to_vec(),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([880.0, 600.0])
            .with_min_inner_size([740.0, 480.0])
            .with_icon(Arc::new(icon)),
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        UI_WINDOW_TITLE,
        options,
        Box::new(|cc| Ok(Box::new(TridentUiApp::new(cc)))),
    )
    .map_err(|e| format!("图形界面启动失败: {e}"))
}
