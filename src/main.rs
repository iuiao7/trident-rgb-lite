#![windows_subsystem = "windows"]
//! Entry point for TridentRGB Lite.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use clap::Parser;
use trident_rgb_lite::config::AppConfig;
use trident_rgb_lite::ene::registers::{ChannelOrder, VERIFIED_CHANNEL_ORDER};
use trident_rgb_lite::probe;
use trident_rgb_lite::startup;
use trident_rgb_lite::tray::{self, WM_APP_SHOW_UI};
use trident_rgb_lite::ui;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, SW_SHOWNORMAL};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Lightweight portable controller for G.Skill DDR5 RGB lighting via PawnIO.
#[derive(Debug, Parser)]
#[command(name = "TridentRgbLite", version, about = "TridentRGB Lite DDR5 RGB 控制器")]
struct Cli {
    /// Run Phase 0 hardware probe and dump detected ENE DRAM stick information.
    #[arg(long)]
    probe: bool,

    /// Test Direct RGB output on one stick: --test-color <stick_idx> <r> <g> <b> [gbr|rbg]
    #[arg(long, num_args = 4..=5, value_names = ["STICK", "R", "G", "B", "ORDER"])]
    test_color: Option<Vec<String>>,

    /// Test hardware effect mode ID (0..=14) on one stick: --test-mode <stick_idx> <mode_id>
    #[arg(long, num_args = 2, value_names = ["STICK", "MODE_ID"])]
    test_mode: Option<Vec<String>>,

    /// Test ASUS Aura USB mainboard & ARGB Static color: --test-mobo <r> <g> <b>
    #[arg(long, num_args = 3, value_names = ["R", "G", "B"])]
    test_mobo: Option<Vec<String>>,

    /// Apply saved configuration silently (used by Windows logon auto-start).
    #[arg(long)]
    apply_silent: bool,

    /// Run only the pure-Win32 system tray and power-event listener.
    #[arg(long)]
    tray: bool,

    /// Run only the configuration window (spawned on demand by tray).
    #[arg(long)]
    ui: bool,
}

fn attach_parent_console_if_present() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elev.TokenIsElevated != 0
    }
}

fn relaunch_elevated(args: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let file: Vec<u16> = exe.to_string_lossy().encode_utf16().chain(Some(0)).collect();
    let params: Vec<u16> = args.encode_utf16().chain(Some(0)).collect();

    let h = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            if args.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(params.as_ptr())
            },
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (h.0 as isize) > 32
}

fn show_error_dialog(msg: &str) {
    let text: Vec<u16> = msg.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = "TridentRGB Lite\0".encode_utf16().collect();
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn run_apply_silent() -> Result<(), String> {
    let cfg = AppConfig::load_or_default(&AppConfig::default_path());
    let _ = startup::apply_with_open_retry(
        || probe::open_live_bus(None),
        &[0, 2, 1],
        &cfg,
        VERIFIED_CHANNEL_ORDER,
        8,
        Duration::from_millis(1500),
    );
    let _ = startup::apply_mobo_saved(&cfg);
    if !cfg.startup_exit_after_apply {
        tray::run_tray_loop()?;
    }
    Ok(())
}

fn main() {
    let cli = Cli::parse();

    if cli.probe || cli.test_color.is_some() || cli.test_mode.is_some() || cli.test_mobo.is_some() {
        attach_parent_console_if_present();
    }

    if cli.probe {
        if let Err(err) = probe::run_probe() {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    let _ = std::fs::write(dir.join("probe-report.txt"), format!("ERROR: {err}\n"));
                }
            }
            eprintln!("ERROR: {err}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(args) = cli.test_color {
        let stick: usize = args[0].parse().unwrap_or(0);
        let r: u8 = args[1].parse().unwrap_or(0);
        let g: u8 = args[2].parse().unwrap_or(0);
        let b: u8 = args[3].parse().unwrap_or(0);
        let order = match args.get(4).map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("rbg") => ChannelOrder::Rbg,
            _ => ChannelOrder::Gbr,
        };
        if let Err(err) = probe::run_test_color(stick, r, g, b, order) {
            eprintln!("ERROR: {err}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(args) = cli.test_mode {
        let stick: usize = args[0].parse().unwrap_or(0);
        let mode_id: u8 = args[1].parse().unwrap_or(5);
        if let Err(err) = probe::run_test_mode(stick, mode_id) {
            eprintln!("ERROR: {err}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(args) = cli.test_mobo {
        let r: u8 = args[0].parse().unwrap_or(0);
        let g: u8 = args[1].parse().unwrap_or(0);
        let b: u8 = args[2].parse().unwrap_or(0);
        if let Err(err) = probe::run_test_mobo(r, g, b) {
            eprintln!("ERROR: {err}");
            std::process::exit(1);
        }
        return;
    }

    if cli.apply_silent {
        if let Err(e) = run_apply_silent() {
            show_error_dialog(&e);
            std::process::exit(1);
        }
        return;
    }

    if !is_elevated() {
        let forward_arg = if cli.tray {
            "--tray"
        } else if cli.ui {
            "--ui"
        } else {
            ""
        };
        if relaunch_elevated(forward_arg) {
            return;
        }
        show_error_dialog("需要管理员权限才能通过 PawnIO 控制内存条灯光。");
        std::process::exit(1);
    }

    if cli.tray {
        if let Err(e) = tray::run_tray_loop() {
            show_error_dialog(&e);
        }
        return;
    }

    if cli.ui {
        if let Err(e) = ui::run_ui_window() {
            show_error_dialog(&e);
        }
        return;
    }

    // Default interactive launch: if already in tray, wake UI; else start tray + UI.
    if tray::notify_tray(WM_APP_SHOW_UI) {
        return;
    }

    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe)
            .arg("--tray")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }

    if let Err(e) = ui::run_ui_window() {
        show_error_dialog(&e);
    }
}
