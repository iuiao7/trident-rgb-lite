//! Phase 0 hardware diagnostic CLI for verifying live ASUS ROG B850 SMBus +
//! G.Skill DDR5 ENE registers before locking GUI constants.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::aura_usb::controller::open_live_aura;
use crate::ene::controller::{EneController, EneDeviceInfo, StickApplyCommand};
use crate::ene::registers::{
    ChannelOrder, EneDirection, EneMode, ENE_DRAM_CANDIDATE_ADDRS, ENE_DRAM_REMAP_ADDR,
    ENE_REG_CONFIG_TABLE, ENE_REG_DIRECT, ENE_REG_DIRECTION, ENE_REG_MODE, ENE_REG_SPEED,
};
use crate::hal::pawnio::PawnIoSmbus;
use crate::hal::{HalError, SmbusTransport};

/// Resolves `SmbusPIIX4.bin` next to the running executable, falling back to
/// `dist/` or `assets/` when launched directly from `target/{debug,release}/`.
pub fn resolve_piix4_module_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let beside = dir.join("SmbusPIIX4.bin");
            if beside.is_file() {
                return beside;
            }
            if let Some(repo_root) = dir.parent().and_then(|p| p.parent()) {
                for rel in [
                    PathBuf::from("dist").join("SmbusPIIX4.bin"),
                    PathBuf::from("assets").join("SmbusPIIX4.bin"),
                ] {
                    let candidate = repo_root.join(rel);
                    if candidate.is_file() {
                        return candidate;
                    }
                }
            }
        }
    }
    PathBuf::from("assets").join("SmbusPIIX4.bin")
}

/// Opens a live [`PawnIoSmbus`] session using the resolved `SmbusPIIX4.bin` module.
pub fn open_live_bus(module_override: Option<&Path>) -> Result<PawnIoSmbus, HalError> {
    let module_path = module_override
        .map(PathBuf::from)
        .unwrap_or_else(resolve_piix4_module_path);
    PawnIoSmbus::open(&module_path)
}

/// Discovers all ENE DRAM sticks across valid AMD PIIX4 ports (`0`, `2`, `1`).
pub fn discover_live_sticks(bus: &mut PawnIoSmbus) -> Result<Vec<EneDeviceInfo>, HalError> {
    EneController::discover(bus, &[0, 2, 1])
}

/// Runs `--probe` with immediate line-by-line flushing to `probe-report.txt` so any
/// port or address delay/error is observable immediately.
pub fn run_probe() -> Result<(), String> {
    let report_path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("probe-report.txt")));

    if let Some(ref p) = report_path {
        let _ = std::fs::write(p, "");
    }

    let log = |line: &str| {
        println!("{line}");
        if let Some(ref p) = report_path {
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "{line}");
                let _ = f.flush();
            }
        }
    };

    let mut bus = open_live_bus(None).map_err(|e| format!("{} ({e:?})", e.user_message_zh()))?;
    let id = bus
        .identity()
        .map_err(|e| format!("读取 PIIX4 身份失败: {} ({e:?})", e.user_message_zh()))?;
    log(&format!(
        "PIIX4 Identity: tag=0x{:X} io_base=0x{:X} pci_ids=0x{:016X}",
        id.controller_tag, id.io_base, id.pci_ids
    ));
    log(&format!("Bus diagnostic: {}", bus.diagnose_bus()));

    match bus.current_port() {
        Ok(p) => {
            log(&format!("Current PIIX4 port before probe: {p}"));
            if p >= 3 {
                log("Resetting leftover port >=3 back to port 0...");
                let _ = bus.select_port(0);
            }
        }
        Err(e) => log(&format!("Query current_port failed: {e:?}")),
    }

    let mut scan_addrs: Vec<u8> = vec![ENE_DRAM_REMAP_ADDR];
    scan_addrs.extend_from_slice(ENE_DRAM_CANDIDATE_ADDRS);

    for port in [0u8, 2u8, 1u8] {
        log(&format!("--- Probing port {port} ---"));
        let mut acks = Vec::new();
        for &addr in &scan_addrs {
            let res = bus.read_byte(port, addr);
            match res {
                Ok(b) => {
                    acks.push(format!("0x{addr:02X}(0x{b:02X})"));
                    let a0 = EneController::read_register(&mut bus, port, addr, 0x00A0).ok();
                    let a1 = EneController::read_register(&mut bus, port, addr, 0x00A1).ok();
                    let mut name_bytes = [0u8; 16];
                    for (i, slot) in name_bytes.iter_mut().enumerate() {
                        *slot = EneController::read_register(
                            &mut bus,
                            port,
                            addr,
                            0x1000 + i as u16,
                        )
                        .unwrap_or(0);
                    }
                    let name = String::from_utf8_lossy(&name_bytes).to_string();
                    let led_count =
                        EneController::read_register(&mut bus, port, addr, ENE_REG_CONFIG_TABLE + 2)
                            .ok();
                    log(&format!(
                        "  ACK port={port} addr=0x{addr:02X}: A0={a0:?} A1={a1:?} name={name:?} led_count={led_count:?}"
                    ));
                }
                Err(HalError::NoResponse) => {}
                Err(e) => {
                    log(&format!("  ERR port={port} addr=0x{addr:02X}: {e:?}"));
                    if matches!(e, HalError::BusBusy | HalError::ServiceUnavailable | HalError::AdminRequired) {
                        break;
                    }
                }
            }
        }
        log(&format!("Port {port} ACK summary: [{}]", acks.join(", ")));
    }

    log("Running EneController::discover on [0, 2, 1]...");
    let sticks = discover_live_sticks(&mut bus)
        .map_err(|e| format!("探测内存条失败: {} ({e:?})", e.user_message_zh()))?;
    log(&format!("Discovered {} ENE DRAM stick(s).", sticks.len()));

    for (idx, stick) in sticks.iter().enumerate() {
        let direct = EneController::read_register(&mut bus, stick.port, stick.addr, ENE_REG_DIRECT)
            .unwrap_or(0);
        let mode = EneController::read_register(&mut bus, stick.port, stick.addr, ENE_REG_MODE)
            .unwrap_or(0);
        let speed = EneController::read_register(&mut bus, stick.port, stick.addr, ENE_REG_SPEED)
            .unwrap_or(0);
        let dir =
            EneController::read_register(&mut bus, stick.port, stick.addr, ENE_REG_DIRECTION)
                .unwrap_or(0);

        log(&format!(
            "\n[Stick {}] port={} addr=0x{:02X} name={:?} led_count={} v2={} mode14={}",
            idx + 1,
            stick.port,
            stick.addr,
            stick.device_name,
            stick.led_count,
            stick.is_v2_layout,
            stick.supports_mode_14
        ));
        log(&format!(
            "  Current state: direct={direct} mode={mode} speed={speed} dir={dir}"
        ));
        log("  Config table (64 bytes):");
        for row in stick.config_table.chunks(16) {
            let hex: Vec<String> = row.iter().map(|b| format!("{b:02X}")).collect();
            log(&format!("    {}", hex.join(" ")));
        }
    }

    log("\n--- Probing ASUS Aura USB Mainboard (0x0B05:0x19AF) ---");
    match open_live_aura() {
        Ok(aura) => {
            log(&format!(
                "ASUS Aura USB detected: firmware={:?}, channels={}",
                aura.firmware,
                aura.channels.len()
            ));
            for ch in &aura.channels {
                log(&format!(
                    "  [Aura Channel {}] kind={:?} effect_ch={} leds={}",
                    ch.index, ch.kind, ch.effect_channel, ch.num_leds
                ));
            }
        }
        Err(e) => {
            log(&format!("ASUS Aura USB probe: {} ({e:?})", e.user_message_zh()));
        }
    }

    log("PROBE_FINISHED");
    Ok(())
}

/// Runs `--test-mobo <r> <g> <b>` to test Static RGB on the ASUS Aura USB mainboard.
pub fn run_test_mobo(r: u8, g: u8, b: u8) -> Result<(), String> {
    let mut aura = open_live_aura().map_err(|e| format!("{} ({e:?})", e.user_message_zh()))?;
    let cmd = StickApplyCommand {
        mode: EneMode::Static,
        colors: vec![[r, g, b]],
        brightness: 100,
        speed: 2,
        direction: EneDirection::Forward,
    };
    aura.apply_uniform(&cmd)
        .map_err(|e| format!("主板写入颜色失败: {} ({e:?})", e.user_message_zh()))?;
    println!(
        "已向主板 Aura ({}, {} 个通道) 写入 Static RGB({r},{g},{b})",
        aura.firmware,
        aura.channels.len()
    );
    Ok(())
}

/// Runs `--test-color <stick_idx> <r> <g> <b> <order>` in Direct mode.
pub fn run_test_color(
    stick_idx: usize,
    r: u8,
    g: u8,
    b: u8,
    order: ChannelOrder,
) -> Result<(), String> {
    let mut bus = open_live_bus(None).map_err(|e| format!("{} ({e:?})", e.user_message_zh()))?;
    let sticks = discover_live_sticks(&mut bus)
        .map_err(|e| format!("探测失败: {} ({e:?})", e.user_message_zh()))?;
    let stick = sticks
        .get(stick_idx)
        .ok_or_else(|| format!("内存条索引 {stick_idx} 超出范围（共检测到 {} 条）", sticks.len()))?;

    let cmd = StickApplyCommand {
        mode: EneMode::Direct,
        colors: vec![[r, g, b]; stick.led_count as usize],
        brightness: 100,
        speed: 2,
        direction: EneDirection::Forward,
    };
    EneController::apply_stick(&mut bus, stick, &cmd, order)
        .map_err(|e| format!("写入颜色失败: {} ({e:?})", e.user_message_zh()))?;
    println!(
        "已向 Stick {} (port={} addr=0x{:02X}) 写入 Direct RGB({r},{g},{b}) [order={order:?}]",
        stick_idx + 1,
        stick.port,
        stick.addr
    );
    Ok(())
}

/// Runs `--test-mode <stick_idx> <mode_id>` for verifying hardware effect IDs.
pub fn run_test_mode(stick_idx: usize, mode_id: u8) -> Result<(), String> {
    let mut bus = open_live_bus(None).map_err(|e| format!("{} ({e:?})", e.user_message_zh()))?;
    let sticks = discover_live_sticks(&mut bus)
        .map_err(|e| format!("探测失败: {} ({e:?})", e.user_message_zh()))?;
    let stick = sticks
        .get(stick_idx)
        .ok_or_else(|| format!("内存条索引 {stick_idx} 超出范围（共检测到 {} 条）", sticks.len()))?;

    let mode = match mode_id {
        0 => EneMode::Off,
        1 => EneMode::Static,
        2 => EneMode::Breathing,
        3 => EneMode::Flashing,
        4 => EneMode::SpectrumCycle,
        5 => EneMode::Rainbow,
        6 => EneMode::SpectrumCycleBreathing,
        7 => EneMode::ChaseFade,
        8 => EneMode::SpectrumCycleChaseFade,
        9 => EneMode::Chase,
        10 => EneMode::SpectrumCycleChase,
        11 => EneMode::Wave,
        12 => EneMode::ChaseRainbowPulse,
        13 => EneMode::RandomFlicker,
        14 => EneMode::DoubleFade,
        _ => return Err(format!("未知灯效编号 {mode_id} (支持 0..=14)")),
    };

    let cmd = StickApplyCommand {
        mode,
        colors: vec![[0, 180, 255]; stick.led_count as usize],
        brightness: 100,
        speed: 2,
        direction: EneDirection::Forward,
    };
    EneController::apply_stick(&mut bus, stick, &cmd, crate::ene::registers::VERIFIED_CHANNEL_ORDER)
        .map_err(|e| format!("切换模式失败: {} ({e:?})", e.user_message_zh()))?;
    println!(
        "已向 Stick {} (port={} addr=0x{:02X}) 写入模式 {} ({})",
        stick_idx + 1,
        stick.port,
        stick.addr,
        mode_id,
        mode.label_zh()
    );
    Ok(())
}
