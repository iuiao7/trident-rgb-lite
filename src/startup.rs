//! Windows Task Scheduler silent elevated auto-start and boot-time SMBus retry logic.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::app_state::AppState;
use crate::aura_usb::controller::open_live_aura;
use crate::aura_usb::AuraError;
use crate::config::AppConfig;
use crate::ene::controller::EneController;
use crate::ene::registers::ChannelOrder;
use crate::hal::{HalError, SmbusTransport};

pub const TASK_NAME: &str = r"\TridentRgbLite\AutoApply";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Pure helper building `schtasks.exe /Create` arguments for elevated logon auto-apply.
pub fn build_schtasks_create_args(exe_path: &Path) -> Vec<String> {
    let tr = format!("\"{}\" --apply-silent", exe_path.display());
    vec![
        "/Create".into(),
        "/TN".into(),
        TASK_NAME.into(),
        "/TR".into(),
        tr,
        "/SC".into(),
        "ONLOGON".into(),
        "/RL".into(),
        "HIGHEST".into(),
        "/F".into(),
    ]
}

/// Builds the Task Scheduler XML definition for `\TridentRgbLite\AutoApply`.
///
/// Uses `<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>` and allows battery execution
/// so a long-running resident tray process is never killed after 72 hours.
pub fn build_auto_start_task_xml(exe_path: &Path) -> String {
    let escaped_exe = exe_path
        .display()
        .to_string()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");

    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{escaped_exe}</Command>
      <Arguments>--apply-silent</Arguments>
    </Exec>
  </Actions>
</Task>"#
    )
}

/// Registers or deletes the Windows Task Scheduler auto-start task without flashing a console.
pub fn set_auto_start(enabled: bool, exe_path: &Path) -> Result<(), String> {
    if !enabled {
        let output = Command::new("schtasks.exe")
            .args(["/Delete", "/TN", TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("无法调用 schtasks.exe: {e}"))?;
        if !output.status.success() && is_auto_start_enabled() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            return Err(format!("删除计划任务失败: {stdout} {stderr}").trim().to_string());
        }
        return Ok(());
    }

    let xml = build_auto_start_task_xml(exe_path);
    let temp_xml = std::env::temp_dir().join("trident_rgb_lite_task.xml");
    let mut utf16 = vec![0xFEFFu16];
    utf16.extend(xml.encode_utf16());
    let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
    std::fs::write(&temp_xml, bytes).map_err(|e| format!("写入临时任务 XML 失败: {e}"))?;

    let output = Command::new("schtasks.exe")
        .args([
            "/Create",
            "/TN",
            TASK_NAME,
            "/XML",
            &temp_xml.to_string_lossy(),
            "/F",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let _ = std::fs::remove_file(&temp_xml);

    let output = output.map_err(|e| format!("无法调用 schtasks.exe: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        Err(format!("计划任务创建失败: {stdout} {stderr}").trim().to_string())
    }
}

/// Queries whether `\TridentRgbLite\AutoApply` currently exists in Task Scheduler.
pub fn is_auto_start_enabled() -> bool {
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Opens PawnIO and applies `cfg`, retrying transient `ServiceUnavailable` and `BusBusy` errors.
pub fn apply_with_open_retry<T, F>(
    mut open_bus: F,
    ports: &[u8],
    cfg: &AppConfig,
    order: ChannelOrder,
    max_attempts: u32,
    delay: Duration,
) -> Result<usize, HalError>
where
    T: SmbusTransport,
    F: FnMut() -> Result<T, HalError>,
{
    let attempts = max_attempts.max(1);
    let mut last_err = None;

    for attempt in 0..attempts {
        let mut bus = match open_bus() {
            Ok(b) => b,
            Err(e @ (HalError::ServiceUnavailable | HalError::BusBusy))
                if attempt + 1 < attempts =>
            {
                last_err = Some(e);
                std::thread::sleep(delay);
                continue;
            }
            Err(e) => return Err(e),
        };

        match apply_once(&mut bus, ports, cfg, order) {
            Ok(count) => return Ok(count),
            Err(HalError::BusBusy) if attempt + 1 < attempts => {
                last_err = Some(HalError::BusBusy);
                std::thread::sleep(delay);
            }
            Err(e) => return Err(e),
        }
    }

    Err(last_err.unwrap_or(HalError::BusBusy))
}

/// Applies `cfg` across discovered sticks, retrying transient `BusBusy` errors.
pub fn apply_config_with_retry<T: SmbusTransport>(
    bus: &mut T,
    ports: &[u8],
    cfg: &AppConfig,
    order: ChannelOrder,
    max_attempts: u32,
    delay: Duration,
) -> Result<usize, HalError> {
    let attempts = max_attempts.max(1);
    let mut last_err = None;

    for attempt in 0..attempts {
        match apply_once(bus, ports, cfg, order) {
            Ok(count) => return Ok(count),
            Err(HalError::BusBusy) if attempt + 1 < attempts => {
                last_err = Some(HalError::BusBusy);
                std::thread::sleep(delay);
            }
            Err(e) => return Err(e),
        }
    }

    Err(last_err.unwrap_or(HalError::BusBusy))
}

fn apply_once<T: SmbusTransport>(
    bus: &mut T,
    ports: &[u8],
    cfg: &AppConfig,
    order: ChannelOrder,
) -> Result<usize, HalError> {
    let sticks = EneController::discover(bus, ports)?;
    let state = AppState::new(cfg.clone());
    for (idx, stick) in sticks.iter().enumerate() {
        let cmd = state.build_apply_command(idx);
        EneController::apply_stick(bus, stick, &cmd, order)?;
    }
    Ok(sticks.len())
}

/// Applies the saved motherboard & ARGB configuration via ASUS Aura USB HID.
pub fn apply_mobo_saved(cfg: &AppConfig) -> Result<usize, AuraError> {
    let mut aura = open_live_aura()?;
    let state = AppState::new(cfg.clone());
    let cmd = state.build_mobo_apply_command();
    aura.apply_uniform(&cmd)?;
    Ok(aura.channels.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ene::registers::{
        byteswap_reg, ENE_CMD_READ_BYTE, ENE_CMD_SET_ADDR, ENE_CMD_WRITE_BLOCK,
        ENE_CMD_WRITE_BYTE, ENE_CONFIG_LED_COUNT, ENE_REG_CONFIG_TABLE, ENE_REG_DEVICE_NAME,
    };
    use std::collections::BTreeMap;

    #[test]
    fn test_schtasks_args_include_highest_rl_and_apply_silent() {
        let args = build_schtasks_create_args(Path::new(r"C:\Tools\TridentRgbLite.exe"));
        let joined = args.join(" ");
        assert!(joined.contains(r"\TridentRgbLite\AutoApply"));
        assert!(joined.contains("ONLOGON"));
        assert!(joined.contains("HIGHEST"));
        assert!(joined.contains("--apply-silent"));
    }

    struct FlakySmbus {
        remaining_busy: u32,
        regs: BTreeMap<u16, u8>,
    }

    impl FlakySmbus {
        fn new(busy_times: u32) -> Self {
            let mut regs = BTreeMap::new();
            for (i, b) in b"AUDA0-E6K5-0101\0".iter().enumerate() {
                regs.insert(ENE_REG_DEVICE_NAME + i as u16, *b);
            }
            regs.insert(ENE_REG_CONFIG_TABLE + ENE_CONFIG_LED_COUNT as u16, 8);
            Self {
                remaining_busy: busy_times,
                regs,
            }
        }
    }

    impl SmbusTransport for FlakySmbus {
        fn quick_write(&mut self, _port: u8, addr: u8) -> Result<(), HalError> {
            if addr == 0x71 {
                Ok(())
            } else {
                Err(HalError::NoResponse)
            }
        }
        fn read_byte(&mut self, _port: u8, addr: u8) -> Result<u8, HalError> {
            if self.remaining_busy > 0 {
                self.remaining_busy -= 1;
                return Err(HalError::BusBusy);
            }
            if addr == 0x71 {
                Ok(0)
            } else {
                Err(HalError::NoResponse)
            }
        }
        fn read_byte_data(&mut self, _port: u8, addr: u8, cmd: u8) -> Result<u8, HalError> {
            if addr != 0x71 {
                return Err(HalError::NoResponse);
            }
            if cmd == ENE_CMD_READ_BYTE {
                let ptr = self.regs.get(&0xFFFF).copied().unwrap_or(0) as u16
                    | ((self.regs.get(&0xFFFE).copied().unwrap_or(0) as u16) << 8);
                return Ok(self.regs.get(&ptr).copied().unwrap_or(0));
            }
            Ok(0)
        }
        fn write_byte_data(&mut self, _port: u8, addr: u8, cmd: u8, val: u8) -> Result<(), HalError> {
            if addr != 0x71 {
                return Err(HalError::NoResponse);
            }
            if cmd == ENE_CMD_WRITE_BYTE {
                let ptr = self.regs.get(&0xFFFF).copied().unwrap_or(0) as u16
                    | ((self.regs.get(&0xFFFE).copied().unwrap_or(0) as u16) << 8);
                self.regs.insert(ptr, val);
            }
            Ok(())
        }
        fn write_word_data(&mut self, _port: u8, addr: u8, cmd: u8, val: u16) -> Result<(), HalError> {
            if addr != 0x71 || cmd != ENE_CMD_SET_ADDR {
                return Err(HalError::NoResponse);
            }
            let reg = byteswap_reg(val);
            self.regs.insert(0xFFFF, (reg & 0xFF) as u8);
            self.regs.insert(0xFFFE, (reg >> 8) as u8);
            Ok(())
        }
        fn write_block_data(&mut self, _port: u8, addr: u8, cmd: u8, data: &[u8]) -> Result<(), HalError> {
            if addr != 0x71 || cmd != ENE_CMD_WRITE_BLOCK {
                return Err(HalError::NoResponse);
            }
            let base = self.regs.get(&0xFFFF).copied().unwrap_or(0) as u16
                | ((self.regs.get(&0xFFFE).copied().unwrap_or(0) as u16) << 8);
            for (i, &b) in data.iter().enumerate() {
                self.regs.insert(base + i as u16, b);
            }
            Ok(())
        }
    }

    #[test]
    fn test_apply_config_with_retry_recovers_from_transient_bus_busy() {
        let mut bus = FlakySmbus::new(2);
        let cfg = AppConfig::default();
        let count = apply_config_with_retry(
            &mut bus,
            &[0],
            &cfg,
            ChannelOrder::Gbr,
            4,
            Duration::from_millis(1),
        )
        .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn test_task_xml_has_no_time_limit_and_allows_battery() {
        let xml = build_auto_start_task_xml(Path::new(r"C:\Tools\TridentRgbLite.exe"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("--apply-silent"));
    }

    #[test]
    fn test_apply_with_opener_retries_service_unavailable() {
        let mut opens = 0u32;
        let cfg = AppConfig::default();
        let count = apply_with_open_retry(
            || {
                opens += 1;
                if opens < 3 {
                    Err(HalError::ServiceUnavailable)
                } else {
                    Ok(FlakySmbus::new(0))
                }
            },
            &[0],
            &cfg,
            ChannelOrder::Rbg,
            4,
            Duration::from_millis(1),
        )
        .unwrap();
        assert_eq!(opens, 3);
        assert_eq!(count, 1);
    }
}
