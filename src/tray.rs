//! Pure-Win32 system tray icon, popup menu, and `WM_POWERBROADCAST` wake recovery.
//!
//! Runs in a minimal hidden-window message loop (~3–5 MB RAM, 0% idle CPU)
//! and spawns `--ui` on demand so OpenGL/GUI memory is never held while minimized.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW,
    IsIconic, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, ShowWindow, TrackPopupMenu, TranslateMessage, CW_USEDEFAULT, HICON,
    IMAGE_ICON, LR_DEFAULTSIZE, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SW_RESTORE,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_POWERBROADCAST, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};

use crate::app_state::AppState;
use crate::config::{AppConfig, PROFILE_COUNT};
use crate::ene::registers::VERIFIED_CHANNEL_ORDER;
use crate::probe;
use crate::startup;

pub const TRAY_WINDOW_CLASS: &str = "TridentRgbLiteTrayClass";
pub const UI_WINDOW_TITLE: &str = "TridentRGB Lite - 内存灯光控制";

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
pub const WM_APP_SHOW_UI: u32 = WM_APP + 2;
pub const WM_APP_EXIT: u32 = WM_APP + 3;

const IDM_SHOW_UI: usize = 1001;
const IDM_PROFILE_BASE: usize = 1010;
const IDM_LED_OFF: usize = 1020;
const IDM_EXIT: usize = 1099;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PBT_APMSUSPEND: u32 = 0x0004;
const PBT_APMRESUMESUSPEND: u32 = 0x0007;
const PBT_APMRESUMEAUTOMATIC: u32 = 0x0012;
const SUSPEND_OFF_WAIT_TIMEOUT: Duration = Duration::from_millis(1200);
const WAKE_COOLDOWN: Duration = Duration::from_secs(2);

/// Coalesces back-to-back Windows power resume events (`PBT_APMRESUMEAUTOMATIC` +
/// `PBT_APMRESUMESUSPEND`) so only one hardware re-apply runs per wake cycle.
#[derive(Debug)]
pub struct WakeCoalescer {
    cooldown: Duration,
    last_trigger: Option<Instant>,
}

impl WakeCoalescer {
    pub fn new(cooldown: Duration) -> Self {
        Self {
            cooldown,
            last_trigger: None,
        }
    }

    pub fn should_trigger(&mut self, now: Instant) -> bool {
        if let Some(prev) = self.last_trigger {
            if now.duration_since(prev) < self.cooldown {
                return false;
            }
        }
        self.last_trigger = Some(now);
        true
    }
}

enum TrayWorkerCmd {
    SwitchProfile(usize),
    ToggleLedOff,
    SuspendOff(mpsc::SyncSender<()>),
    WakeReapply,
}

static WORKER_TX: OnceLock<Sender<TrayWorkerCmd>> = OnceLock::new();

fn tray_worker() -> &'static Sender<TrayWorkerCmd> {
    WORKER_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<TrayWorkerCmd>();
        std::thread::spawn(move || {
            let mut wake_gate = WakeCoalescer::new(WAKE_COOLDOWN);
            while let Ok(cmd) = rx.recv() {
                match cmd {
                    TrayWorkerCmd::SwitchProfile(idx) => handle_tray_profile_switch(idx),
                    TrayWorkerCmd::ToggleLedOff => handle_tray_led_off_toggle(),
                    TrayWorkerCmd::SuspendOff(done_tx) => {
                        apply_sleep_off_to_hardware();
                        let _ = done_tx.send(());
                    }
                    TrayWorkerCmd::WakeReapply => {
                        if wake_gate.should_trigger(Instant::now()) {
                            std::thread::sleep(Duration::from_millis(600));
                            apply_saved_to_hardware();
                        }
                    }
                }
            }
        });
        tx
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Returns the HWND of an existing tray instance, if one is running.
pub fn find_tray_window() -> Option<HWND> {
    let cls = wide(TRAY_WINDOW_CLASS);
    let hwnd = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) }.ok()?;
    if hwnd.0.is_null() {
        None
    } else {
        Some(hwnd)
    }
}

/// Posts a control message (`WM_APP_SHOW_UI` or `WM_APP_EXIT`) to the running tray window.
pub fn notify_tray(msg: u32) -> bool {
    if let Some(hwnd) = find_tray_window() {
        unsafe {
            let _ = PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0));
        }
        return true;
    }
    false
}

/// Spawns the `--ui` process (or focuses it if already open).
pub fn open_or_focus_ui() {
    let title = wide(UI_WINDOW_TITLE);
    if let Ok(ui_hwnd) = unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) } {
        if !ui_hwnd.0.is_null() {
            unsafe {
                if IsIconic(ui_hwnd).as_bool() {
                    let _ = ShowWindow(ui_hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(ui_hwnd);
            }
            return;
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe)
            .arg("--ui")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

fn load_or_create_tray_icon(hinst: windows::Win32::Foundation::HMODULE) -> HICON {
    if let Ok(handle) = unsafe {
        LoadImageW(
            Some(hinst.into()),
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE,
        )
    } {
        if !handle.0.is_null() {
            return HICON(handle.0);
        }
    }
    create_ram_tray_icon()
}

/// Builds a compact 32x32 RGB-accented RAM stick tray icon in memory (fallback if resource missing).
fn create_ram_tray_icon() -> HICON {
    const W: usize = 32;
    const H: usize = 32;
    let mut xor_bgra = vec![0u8; W * H * 4];
    let mut and_mask = vec![0xFFu8; (W * H) / 8];

    for y in 0..H {
        for x in 0..W {
            let inside = (5..=26).contains(&x) && (4..=27).contains(&y);
            if !inside {
                continue;
            }
            let idx = (y * W + x) * 4;
            let mask_byte = (y * W + x) / 8;
            let mask_bit = 7 - ((y * W + x) % 8);
            and_mask[mask_byte] &= !(1 << mask_bit);

            // Top RGB light bar (rows 5..9), dark heatsink body below.
            let (r, g, b) = if (5..=9).contains(&y) && (7..=24).contains(&x) {
                let t = (x - 7) as f32 / 17.0;
                if t < 0.33 {
                    (255, (t * 3.0 * 220.0) as u8, 80)
                } else if t < 0.66 {
                    (40, 230, ((t - 0.33) * 3.0 * 255.0) as u8)
                } else {
                    (((t - 0.66) * 3.0 * 220.0) as u8, 120, 255)
                }
            } else if x == 5 || x == 26 || y == 4 || y == 27 {
                (170, 180, 195)
            } else {
                (34, 38, 46)
            };

            xor_bgra[idx] = b;
            xor_bgra[idx + 1] = g;
            xor_bgra[idx + 2] = r;
            xor_bgra[idx + 3] = 255;
        }
    }

    unsafe {
        CreateIcon(
            None,
            W as i32,
            H as i32,
            1,
            32,
            and_mask.as_ptr(),
            xor_bgra.as_ptr(),
        )
        .unwrap_or_default()
    }
}

fn add_tray_icon(hwnd: HWND, icon: HICON) {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY_CALLBACK;
    nid.hIcon = icon;

    let tip = "TridentRGB Lite - 内存灯光控制";
    for (i, ch) in tip.encode_utf16().take(nid.szTip.len() - 1).enumerate() {
        nid.szTip[i] = ch;
    }

    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Builds an in-memory off configuration for system sleep without touching `config.json`.
pub fn build_sleep_off_config(cfg: &AppConfig) -> Option<AppConfig> {
    if !cfg.sleep_led_off || cfg.led_off {
        return None;
    }
    let mut off_cfg = cfg.clone();
    off_cfg.led_off = true;
    Some(off_cfg)
}

fn apply_hardware_config(cfg: &AppConfig, attempts: u32, retry_delay: Duration) {
    if let Ok(mut bus) = probe::open_live_bus(None) {
        let _ = startup::apply_config_with_retry(
            &mut bus,
            &[0, 2, 1],
            cfg,
            VERIFIED_CHANNEL_ORDER,
            attempts,
            retry_delay,
        );
    }
    let _ = startup::apply_mobo_saved(cfg);
}

fn apply_saved_to_hardware() {
    let cfg = AppConfig::load_or_default(&AppConfig::default_path());
    apply_hardware_config(&cfg, 4, Duration::from_millis(250));
}

fn apply_sleep_off_to_hardware() {
    let cfg = AppConfig::load_or_default(&AppConfig::default_path());
    if let Some(off_cfg) = build_sleep_off_config(&cfg) {
        apply_hardware_config(&off_cfg, 2, Duration::from_millis(80));
    }
}

fn handle_tray_profile_switch(profile_idx: usize) {
    let path = AppConfig::default_path();
    let cfg = AppConfig::load_or_default(&path);
    let mut state = AppState::new(cfg);
    state.select_profile(profile_idx);
    let _ = state.apply(&path);
    apply_saved_to_hardware();
}

fn handle_tray_led_off_toggle() {
    let path = AppConfig::default_path();
    let cfg = AppConfig::load_or_default(&path);
    let mut state = AppState::new(cfg);
    state.toggle_led_off();
    let _ = state.apply(&path);
    apply_saved_to_hardware();
}

fn show_context_menu(hwnd: HWND) {
    let cfg = AppConfig::load_or_default(&AppConfig::default_path());
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };

    let show_label = wide("显示主界面");
    let _ = unsafe { AppendMenuW(menu, MF_STRING, IDM_SHOW_UI, PCWSTR(show_label.as_ptr())) };
    let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };

    for idx in 0..PROFILE_COUNT {
        let label = wide(&cfg.profiles[idx].name);
        let checked = !cfg.led_off && cfg.active_profile == idx;
        let flags = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
        let _ = unsafe { AppendMenuW(menu, flags, IDM_PROFILE_BASE + idx, PCWSTR(label.as_ptr())) };
    }

    let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
    let off_label = wide("一键关灯 (LED OFF)");
    let off_flags = MF_STRING | if cfg.led_off { MF_CHECKED } else { MF_UNCHECKED };
    let _ = unsafe { AppendMenuW(menu, off_flags, IDM_LED_OFF, PCWSTR(off_label.as_ptr())) };

    let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
    let exit_label = wide("退出");
    let _ = unsafe { AppendMenuW(menu, MF_STRING, IDM_EXIT, PCWSTR(exit_label.as_ptr())) };

    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
    }
}

static mut TASKBAR_CREATED_MSG: u32 = 0;
static mut TRAY_HICON: HICON = HICON(std::ptr::null_mut());

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let tb_msg = unsafe { TASKBAR_CREATED_MSG };
    if tb_msg != 0 && msg == tb_msg {
        let icon = unsafe { TRAY_HICON };
        add_tray_icon(hwnd, icon);
        return LRESULT(0);
    }

    match msg {
        WM_TRAY_CALLBACK => {
            let event = lparam.0 as u32;
            if event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK {
                open_or_focus_ui();
            } else if event == WM_RBUTTONUP {
                show_context_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            if cmd == IDM_SHOW_UI {
                open_or_focus_ui();
            } else if (IDM_PROFILE_BASE..IDM_PROFILE_BASE + PROFILE_COUNT).contains(&cmd) {
                let _ = tray_worker().send(TrayWorkerCmd::SwitchProfile(cmd - IDM_PROFILE_BASE));
            } else if cmd == IDM_LED_OFF {
                let _ = tray_worker().send(TrayWorkerCmd::ToggleLedOff);
            } else if cmd == IDM_EXIT {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            let evt = wparam.0 as u32;
            if evt == PBT_APMSUSPEND {
                let (done_tx, done_rx) = mpsc::sync_channel::<()>(1);
                if tray_worker().send(TrayWorkerCmd::SuspendOff(done_tx)).is_ok() {
                    // Wait briefly so LEDs shut off cleanly before S3 sleep suspends CPU execution.
                    let _ = done_rx.recv_timeout(SUSPEND_OFF_WAIT_TIMEOUT);
                }
            } else if evt == PBT_APMRESUMEAUTOMATIC || evt == PBT_APMRESUMESUSPEND {
                let _ = tray_worker().send(TrayWorkerCmd::WakeReapply);
            }
            LRESULT(1)
        }
        WM_APP_SHOW_UI => {
            open_or_focus_ui();
            LRESULT(0)
        }
        WM_APP_EXIT => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            remove_tray_icon(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Runs the blocking Win32 tray + power-event message loop until the user exits.
pub fn run_tray_loop() -> Result<(), String> {
    if find_tray_window().is_some() {
        return Ok(());
    }

    unsafe {
        let tb = wide("TaskbarCreated");
        TASKBAR_CREATED_MSG = RegisterWindowMessageW(PCWSTR(tb.as_ptr()));
    }

    let hinst = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW: {e}"))?;
    let class_name = wide(TRAY_WINDOW_CLASS);
    let wc = WNDCLASSW {
        lpfnWndProc: Some(tray_wnd_proc),
        hInstance: hinst.into(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };

    let title = wide("TridentRGB Lite Tray");
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW: {e}"))?;

    let icon = load_or_create_tray_icon(hinst);
    unsafe { TRAY_HICON = icon };
    add_tray_icon(hwnd, icon);

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if !icon.0.is_null() {
            let _ = DestroyIcon(icon);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn test_wake_coalescer_deduplicates_back_to_back_resume_events() {
        let mut gate = WakeCoalescer::new(Duration::from_secs(2));
        let t0 = Instant::now();
        assert!(gate.should_trigger(t0));
        assert!(!gate.should_trigger(t0 + Duration::from_millis(200)));
        assert!(gate.should_trigger(t0 + Duration::from_secs(3)));
    }

    #[test]
    fn test_build_sleep_off_config_respects_flags_without_mutating_source() {
        let mut cfg = AppConfig::default();
        assert!(cfg.sleep_led_off);
        let off = build_sleep_off_config(&cfg).expect("expected sleep-off config");
        assert!(off.led_off);
        assert!(!cfg.led_off);

        cfg.sleep_led_off = false;
        assert!(build_sleep_off_config(&cfg).is_none());

        cfg.sleep_led_off = true;
        cfg.led_off = true;
        assert!(build_sleep_off_config(&cfg).is_none());
    }
}
