#![windows_subsystem = "windows"]
//! Entry point for TridentRGB Lite.

use clap::Parser;
use trident_rgb_lite::ene::registers::ChannelOrder;
use trident_rgb_lite::probe;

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

    /// Apply saved configuration silently (used by Windows logon auto-start).
    #[arg(long)]
    apply_silent: bool,
}

fn attach_parent_console_if_present() {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    attach_parent_console_if_present();
    let cli = Cli::parse();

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

    if cli.apply_silent {
        println!("Silent apply command ready (will be wired in Task 6).");
    }
}
