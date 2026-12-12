//! Pure 65-byte HID protocol framing and config-table decoding for ASUS Aura USB mainboards.

use crate::aura_usb::AuraError;
use crate::ene::registers::EneMode;

pub const ASUS_VID: u16 = 0x0B05;
pub const AURA_MAINBOARD_PIDS: &[u16] = &[0x18F3, 0x1939, 0x19AF, 0x1AA6, 0x1BED];
pub const AURA_19AF_USAGE_PAGE: u16 = 0xFF72;
pub const AURA_19AF_USAGE: u16 = 0x00A1;

pub const REPORT_ID: u8 = 0xEC;
pub const REPORT_LEN: usize = 65;

pub const CMD_SET_EFFECT: u8 = 0x35;
pub const CMD_SET_EFFECT_COLOR: u8 = 0x36;
pub const CMD_SET_GEN1: u8 = 0x52;
pub const CMD_REQ_FIRMWARE: u8 = 0x82;
pub const CMD_REQ_CONFIG: u8 = 0xB0;
pub const REPLY_FIRMWARE: u8 = 0x02;
pub const REPLY_CONFIG: u8 = 0x30;

/// Kind of lighting channel exposed by an ASUS Aura USB mainboard controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuraChannelKind {
    Onboard,
    ArgbHeader,
}

/// Decoded Aura channel entry from the 60-byte config table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuraChannel {
    pub index: usize,
    pub kind: AuraChannelKind,
    pub effect_channel: u8,
    pub num_leds: u8,
}

/// Decodes OpenRGB's ASUS Aura config table layout (60 bytes starting at `reply[4..64]`).
pub fn decode_config_table(firmware: &str, table: &[u8]) -> Vec<AuraChannel> {
    if table.len() < 0x1E {
        return Vec::new();
    }
    let total_onboard = table[0x1B];
    let addressable = table[0x02];
    let argb_from_zero = firmware.starts_with("AULA3-AR32");

    let mut out = Vec::new();
    let mut effect_channel = 0u8;

    if total_onboard > 0 {
        let mainboard_ch = if argb_from_zero {
            addressable
        } else {
            let ch = effect_channel;
            effect_channel = effect_channel.saturating_add(1);
            ch
        };
        out.push(AuraChannel {
            index: 0,
            kind: AuraChannelKind::Onboard,
            effect_channel: mainboard_ch,
            num_leds: total_onboard,
        });
    }

    for i in 0..addressable {
        let ch = if argb_from_zero { i } else { effect_channel };
        if !argb_from_zero {
            effect_channel = effect_channel.saturating_add(1);
        }
        out.push(AuraChannel {
            index: out.len(),
            kind: AuraChannelKind::ArgbHeader,
            effect_channel: ch,
            num_leds: 1,
        });
    }

    out
}

/// Maps an [`EneMode`] to the ASUS Aura USB hardware effect ID.
///
/// Direct mode (`0xFF`) requires continuous host streaming, so in single-apply
/// mode it maps to hardware Static (`1`) using the primary LED color.
pub fn map_ene_mode_to_aura_mode(mode: EneMode) -> u8 {
    match mode {
        EneMode::Direct => 1,
        EneMode::DoubleFade => 5,
        other => other.register_value().unwrap_or(5),
    }
}

/// Builds the `0xEC 0x35` SetEffect 65-byte HID report.
pub fn build_effect_packet(effect_channel: u8, mode_byte: u8) -> [u8; REPORT_LEN] {
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    buf[1] = CMD_SET_EFFECT;
    buf[2] = effect_channel;
    buf[3] = 0x00;
    buf[4] = 0x00; // Not shutdown effect
    buf[5] = mode_byte;
    buf
}

/// Builds the `0xEC 0x36` SetEffectColor 65-byte HID report with brightness scaling.
pub fn build_effect_color_packet(
    start_led: usize,
    num_leds: usize,
    rgb: [u8; 3],
    brightness: u8,
) -> Result<[u8; REPORT_LEN], AuraError> {
    let end_offset = 5usize
        .checked_add(3usize.saturating_mul(start_led.saturating_add(num_leds)))
        .ok_or_else(|| AuraError::IoFailed("Aura color offset overflow".into()))?;
    if end_offset > REPORT_LEN || start_led + num_leds > 16 {
        return Err(AuraError::IoFailed(format!(
            "Aura channel LED range {start_led}..{} exceeds single 65-byte report",
            start_led + num_leds
        )));
    }

    let scale = brightness.min(100) as u16;
    let scaled = [
        ((rgb[0] as u16 * scale) / 100) as u8,
        ((rgb[1] as u16 * scale) / 100) as u8,
        ((rgb[2] as u16 * scale) / 100) as u8,
    ];

    let mask: u16 = if num_leds == 0 {
        0
    } else {
        ((((1u32 << num_leds) - 1) << start_led) & 0xFFFF) as u16
    };

    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    buf[1] = CMD_SET_EFFECT_COLOR;
    buf[2] = (mask >> 8) as u8;
    buf[3] = (mask & 0xFF) as u8;
    buf[4] = 0x00;

    for led in 0..num_leds {
        let base = 5 + 3 * (start_led + led);
        buf[base..base + 3].copy_from_slice(&scaled);
    }

    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_config_table_standard_and_aula3_ar32() {
        let mut table = [0u8; 60];
        table[0x1B] = 4; // 4 onboard LEDs
        table[0x02] = 2; // 2 ARGB headers

        let std_channels = decode_config_table("AULA3-6K75-0205", &table);
        assert_eq!(std_channels.len(), 3);
        assert_eq!(std_channels[0].effect_channel, 0);
        assert_eq!(std_channels[0].num_leds, 4);
        assert_eq!(std_channels[1].effect_channel, 1);
        assert_eq!(std_channels[2].effect_channel, 2);

        let ar32_channels = decode_config_table("AULA3-AR32-0207", &table);
        assert_eq!(ar32_channels.len(), 3);
        assert_eq!(ar32_channels[0].effect_channel, 2);
        assert_eq!(ar32_channels[1].effect_channel, 0);
        assert_eq!(ar32_channels[2].effect_channel, 1);
    }

    #[test]
    fn test_build_effect_and_color_packets_encode_mask_and_brightness() {
        let fx = build_effect_packet(1, 5);
        assert_eq!(&fx[0..6], &[0xEC, 0x35, 1, 0x00, 0x00, 5]);

        let color = build_effect_color_packet(4, 2, [200, 100, 50], 50).unwrap();
        // Mask for start=4, count=2 => (0b11 << 4) = 0x0030
        assert_eq!(&color[0..5], &[0xEC, 0x36, 0x00, 0x30, 0x00]);
        // Color bytes start at 5 + 3*4 = 17, scaled 50% => [100, 50, 25] x 2
        assert_eq!(&color[17..23], &[100, 50, 25, 100, 50, 25]);
    }

    #[test]
    fn test_build_effect_color_packet_rejects_buffer_overflow() {
        let err = build_effect_color_packet(19, 2, [255, 255, 255], 100).unwrap_err();
        assert!(matches!(err, AuraError::IoFailed(_)));
    }
}
