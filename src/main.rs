#![windows_subsystem = "windows"]
//! Entry point for TridentRGB Lite.

use clap::Parser;

/// Lightweight portable controller for G.Skill DDR5 RGB lighting via PawnIO.
#[derive(Debug, Parser)]
#[command(name = "TridentRgbLite", version, about = "TridentRGB Lite DDR5 RGB 控制器")]
struct Cli {
    /// Run Phase 0 hardware probe and dump detected ENE DRAM stick information.
    #[arg(long)]
    probe: bool,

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
        println!("Probe command ready (will be wired in Task 4).");
    } else if cli.apply_silent {
        println!("Silent apply command ready (will be wired in Task 6).");
    }
}
