//! High-level ASUS Aura USB mainboard controller & `hidapi` transport.

use hidapi::{HidApi, HidDevice};

use crate::aura_usb::protocol::{
    build_effect_color_packet, build_effect_packet, decode_config_table, map_ene_mode_to_aura_mode,
    AuraChannel, ASUS_VID, AURA_19AF_USAGE, AURA_19AF_USAGE_PAGE, AURA_MAINBOARD_PIDS,
    CMD_REQ_CONFIG, CMD_REQ_FIRMWARE, CMD_SET_GEN1, REPLY_CONFIG, REPLY_FIRMWARE, REPORT_ID,
    REPORT_LEN,
};
use crate::aura_usb::{AuraError, AuraTransport};
use crate::ene::controller::StickApplyCommand;

const REPLY_TIMEOUT_MS: i32 = 500;

/// Controls onboard motherboard RGB and ARGB headers via a 65-byte [`AuraTransport`].
pub struct AuraMainboardController<T: AuraTransport> {
    transport: T,
    pub firmware: String,
    pub channels: Vec<AuraChannel>,
}

impl<T: AuraTransport> AuraMainboardController<T> {
    /// Queries firmware & config table, decodes channels, and sends `SetGen1`.
    pub fn init(mut transport: T) -> Result<Self, AuraError> {
        let fw_reply = Self::request_reply(&mut transport, CMD_REQ_FIRMWARE, REPLY_FIRMWARE)?;
        let fw_end = fw_reply[2..18]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(16);
        let firmware = String::from_utf8_lossy(&fw_reply[2..2 + fw_end])
            .trim()
            .to_string();

        let cfg_reply = Self::request_reply(&mut transport, CMD_REQ_CONFIG, REPLY_CONFIG)?;
        let channels = decode_config_table(&firmware, &cfg_reply[4..64]);

        let mut gen1 = [0u8; REPORT_LEN];
        gen1[0] = REPORT_ID;
        gen1[1] = CMD_SET_GEN1;
        gen1[2] = 0x53;
        gen1[3] = 0x00;
        gen1[4] = 0x01;
        transport.write_report(&gen1)?;

        Ok(Self {
            transport,
            firmware,
            channels,
        })
    }

    fn request_reply(
        transport: &mut T,
        cmd: u8,
        expected_reply: u8,
    ) -> Result<[u8; REPORT_LEN], AuraError> {
        let mut req = [0u8; REPORT_LEN];
        req[0] = REPORT_ID;
        req[1] = cmd;
        transport.write_report(&req)?;

        for _ in 0..8 {
            let reply = transport.read_report(REPLY_TIMEOUT_MS)?;
            if reply[0] == REPORT_ID && reply[1] == expected_reply {
                return Ok(reply);
            }
        }
        Err(AuraError::Timeout)
    }

    /// Applies `cmd` uniformly across all onboard and ARGB header channels.
    pub fn apply_uniform(&mut self, cmd: &StickApplyCommand) -> Result<(), AuraError> {
        let mode_byte = map_ene_mode_to_aura_mode(cmd.mode);
        let primary_rgb = cmd.colors.first().copied().unwrap_or([0, 180, 255]);

        let mut start_led = 0usize;
        for ch in &self.channels {
            let fx = build_effect_packet(ch.effect_channel, mode_byte);
            self.transport.write_report(&fx)?;

            let count = ch.num_leds as usize;
            if start_led + count <= 16 && 5 + 3 * (start_led + count) <= REPORT_LEN {
                let color_pkt =
                    build_effect_color_packet(start_led, count, primary_rgb, cmd.brightness)?;
                self.transport.write_report(&color_pkt)?;
            }
            start_led = start_led.saturating_add(count);
        }
        Ok(())
    }

    /// Accesses the underlying transport (for diagnostics/testing).
    pub fn transport(&self) -> &T {
        &self.transport
    }
}

/// Live Windows `hidapi` transport for ASUS Aura `0x0B05` mainboards.
pub struct HidapiAuraTransport {
    device: HidDevice,
}

impl AuraTransport for HidapiAuraTransport {
    fn write_report(&mut self, report: &[u8; REPORT_LEN]) -> Result<(), AuraError> {
        self.device
            .write(report)
            .map(|_| ())
            .map_err(|e| AuraError::IoFailed(e.to_string()))
    }

    fn read_report(&mut self, timeout_ms: i32) -> Result<[u8; REPORT_LEN], AuraError> {
        let mut buf = [0u8; REPORT_LEN];
        let n = self
            .device
            .read_timeout(&mut buf, timeout_ms)
            .map_err(|e| AuraError::IoFailed(e.to_string()))?;
        if n == 0 {
            return Err(AuraError::Timeout);
        }
        Ok(buf)
    }
}

/// Opens the first compatible ASUS Aura USB mainboard controller found on the system.
pub fn open_live_aura() -> Result<AuraMainboardController<HidapiAuraTransport>, AuraError> {
    let api = HidApi::new().map_err(|e| AuraError::IoFailed(e.to_string()))?;
    let mut saw_matching_device = false;
    let mut last_open_err = None;

    for info in api.device_list() {
        if info.vendor_id() != ASUS_VID || !AURA_MAINBOARD_PIDS.contains(&info.product_id()) {
            continue;
        }
        if info.product_id() == 0x19AF
            && (info.usage_page() != AURA_19AF_USAGE_PAGE || info.usage() != AURA_19AF_USAGE)
        {
            continue;
        }
        saw_matching_device = true;
        match info.open_device(&api) {
            Ok(device) => {
                return AuraMainboardController::init(HidapiAuraTransport { device });
            }
            Err(e) => {
                last_open_err = Some(e.to_string());
            }
        }
    }

    if saw_matching_device {
        Err(AuraError::AccessDeniedOrInUse(
            last_open_err.unwrap_or_default(),
        ))
    } else {
        Err(AuraError::NotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aura_usb::protocol::{REPLY_CONFIG, REPLY_FIRMWARE, REPORT_ID};
    use crate::ene::registers::{EneDirection, EneMode};
    use std::collections::VecDeque;

    #[derive(Default)]
    struct MockAuraTransport {
        writes: Vec<[u8; REPORT_LEN]>,
        replies: VecDeque<[u8; REPORT_LEN]>,
    }

    impl AuraTransport for MockAuraTransport {
        fn write_report(&mut self, report: &[u8; REPORT_LEN]) -> Result<(), AuraError> {
            self.writes.push(*report);
            Ok(())
        }
        fn read_report(&mut self, _timeout_ms: i32) -> Result<[u8; REPORT_LEN], AuraError> {
            self.replies.pop_front().ok_or(AuraError::Timeout)
        }
    }

    #[test]
    fn test_init_and_apply_uniform_across_onboard_and_argb() {
        let mut mock = MockAuraTransport::default();
        let mut fw = [0u8; REPORT_LEN];
        fw[0] = REPORT_ID;
        fw[1] = REPLY_FIRMWARE;
        fw[2..16].copy_from_slice(b"AULA3-6K75-020");
        mock.replies.push_back(fw);

        let mut cfg = [0u8; REPORT_LEN];
        cfg[0] = REPORT_ID;
        cfg[1] = REPLY_CONFIG;
        cfg[4 + 0x1B] = 3;
        cfg[4 + 0x02] = 1;
        mock.replies.push_back(cfg);

        let mut ctrl = AuraMainboardController::init(mock).unwrap();
        assert_eq!(ctrl.channels.len(), 2);
        assert_eq!(
            &ctrl.transport().writes[2][0..5],
            &[0xEC, 0x52, 0x53, 0x00, 0x01]
        );

        let cmd = StickApplyCommand {
            mode: EneMode::Static,
            colors: vec![[10, 20, 30]],
            brightness: 100,
            speed: 2,
            direction: EneDirection::Forward,
        };
        ctrl.apply_uniform(&cmd).unwrap();
        assert_eq!(ctrl.transport().writes.len(), 7);
    }
}
