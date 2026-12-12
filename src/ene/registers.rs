//! Register constants, mode enums, and pure packet-encoding helpers for ENE DRAM RGB controllers.

use serde::{Deserialize, Serialize};

/// SMBus command bytes used by the 16-bit ENE register tunnel.
pub const ENE_CMD_SET_ADDR: u8 = 0x00;
pub const ENE_CMD_WRITE_BYTE: u8 = 0x01;
pub const ENE_CMD_WRITE_BLOCK: u8 = 0x03;
pub const ENE_CMD_READ_BYTE: u8 = 0x81;

/// 16-bit ENE internal register addresses.
pub const ENE_REG_DEVICE_NAME: u16 = 0x1000;
pub const ENE_REG_MICRON_CHECK: u16 = 0x1030;
pub const ENE_REG_CONFIG_TABLE: u16 = 0x1C00;
pub const ENE_REG_COLORS_DIRECT_V1: u16 = 0x8000;
pub const ENE_REG_COLORS_EFFECT_V1: u16 = 0x8010;
pub const ENE_REG_DIRECT: u16 = 0x8020;
pub const ENE_REG_MODE: u16 = 0x8021;
pub const ENE_REG_SPEED: u16 = 0x8022;
pub const ENE_REG_DIRECTION: u16 = 0x8023;
pub const ENE_REG_APPLY: u16 = 0x80A0;
pub const ENE_REG_SLOT_INDEX: u16 = 0x80F8;
pub const ENE_REG_I2C_ADDRESS: u16 = 0x80F9;
pub const ENE_REG_COLORS_DIRECT_V2: u16 = 0x8100;
pub const ENE_REG_COLORS_EFFECT_V2: u16 = 0x8160;

pub const ENE_APPLY_VAL: u8 = 0x01;
pub const ENE_SAVE_VAL: u8 = 0xAA;

pub const ENE_CONFIG_LED_COUNT: usize = 0x02;
pub const ENE_CONFIG_CHANNEL_V1: usize = 0x13;
pub const ENE_LED_CHANNEL_DRAM_3: u8 = 0x0E;
pub const ENE_NUM_ZONES: usize = 8;

/// Broadcast pre-remap address used by unmapped ENE DRAM modules.
pub const ENE_DRAM_REMAP_ADDR: u8 = 0x77;

/// Safe candidate SMBus addresses for ENE DRAM discovery
/// (strictly excludes DDR5 PMIC `0x48..=0x4F` and SPD `0x50..=0x57`).
pub const ENE_DRAM_CANDIDATE_ADDRS: &[u8] = &[
    0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x66, 0x67, 0x39, 0x3A, 0x3B, 0x3C, 0x3D,
];

/// Color byte ordering expected by the ENE DRAM hardware registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelOrder {
    /// `[G, B, R]` byte order (reported on newer DDR5 ENE controllers).
    Gbr,
    /// `[R, B, G]` byte order (classic OpenRGB `ENESMBusController` order).
    Rbg,
}

/// Verified hardware channel order (confirmed on target ASUS ROG B850-G + G.Skill DDR5
/// `AUDA0-E6K5-0101` in Phase 0: `0x71` = left stick, `0x73` = right stick, `[R, B, G]` byte order).
pub const VERIFIED_CHANNEL_ORDER: ChannelOrder = ChannelOrder::Rbg;

/// Lighting modes supported by G.Skill / ENE DRAM controllers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EneMode {
    Off,
    Static,
    Breathing,
    Flashing,
    SpectrumCycle,
    Rainbow,
    SpectrumCycleBreathing,
    ChaseFade,
    SpectrumCycleChaseFade,
    Chase,
    SpectrumCycleChase,
    Wave,
    ChaseRainbowPulse,
    RandomFlicker,
    DoubleFade,
    Direct,
}

impl EneMode {
    /// All interactive lighting modes in Simplified Chinese UI order.
    pub const ALL_UI_MODES: &'static [EneMode] = &[
        EneMode::Direct,
        EneMode::Static,
        EneMode::Breathing,
        EneMode::Flashing,
        EneMode::SpectrumCycle,
        EneMode::Rainbow,
        EneMode::SpectrumCycleBreathing,
        EneMode::ChaseFade,
        EneMode::SpectrumCycleChaseFade,
        EneMode::Chase,
        EneMode::SpectrumCycleChase,
        EneMode::Wave,
        EneMode::ChaseRainbowPulse,
        EneMode::RandomFlicker,
        EneMode::DoubleFade,
    ];

    /// Returns the Simplified Chinese display name matching G.Skill terminology.
    pub fn label_zh(self) -> &'static str {
        match self {
            EneMode::Off => "关灯 (LED OFF)",
            EneMode::Direct => "手动 (逐灯珠)",
            EneMode::Static => "静态",
            EneMode::Breathing => "呼吸",
            EneMode::Flashing => "同步闪烁",
            EneMode::SpectrumCycle => "循环",
            EneMode::Rainbow => "彩虹",
            EneMode::SpectrumCycleBreathing => "呼吸彩虹",
            EneMode::ChaseFade => "彗星",
            EneMode::SpectrumCycleChaseFade => "彗星彩虹",
            EneMode::Chase => "闪烁",
            EneMode::SpectrumCycleChase => "闪烁彩虹",
            EneMode::Wave => "波浪",
            EneMode::ChaseRainbowPulse => "溜溜球",
            EneMode::RandomFlicker => "星空",
            EneMode::DoubleFade => "默认渐变",
        }
    }

    /// Returns the ENE `ENE_REG_MODE` register byte (`None` for Direct).
    pub fn register_value(self) -> Option<u8> {
        match self {
            EneMode::Off => Some(0),
            EneMode::Static => Some(1),
            EneMode::Breathing => Some(2),
            EneMode::Flashing => Some(3),
            EneMode::SpectrumCycle => Some(4),
            EneMode::Rainbow => Some(5),
            EneMode::SpectrumCycleBreathing => Some(6),
            EneMode::ChaseFade => Some(7),
            EneMode::SpectrumCycleChaseFade => Some(8),
            EneMode::Chase => Some(9),
            EneMode::SpectrumCycleChase => Some(10),
            EneMode::Wave => Some(11),
            EneMode::ChaseRainbowPulse => Some(12),
            EneMode::RandomFlicker => Some(13),
            EneMode::DoubleFade => Some(14),
            EneMode::Direct => None,
        }
    }

    /// Whether this mode uses user-selected RGB colors (as opposed to fixed/rainbow palettes).
    pub fn uses_custom_colors(self) -> bool {
        matches!(
            self,
            EneMode::Direct
                | EneMode::Static
                | EneMode::Breathing
                | EneMode::Flashing
                | EneMode::ChaseFade
                | EneMode::Chase
        )
    }

    /// Whether this mode uses the speed parameter.
    pub fn uses_speed(self) -> bool {
        !matches!(self, EneMode::Off | EneMode::Direct | EneMode::Static)
    }

    /// Whether this mode uses the direction parameter.
    pub fn uses_direction(self) -> bool {
        matches!(
            self,
            EneMode::Rainbow
                | EneMode::ChaseFade
                | EneMode::SpectrumCycleChaseFade
                | EneMode::Chase
                | EneMode::SpectrumCycleChase
                | EneMode::Wave
                | EneMode::ChaseRainbowPulse
        )
    }
}

/// Effect animation direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EneDirection {
    Forward = 0,
    Reverse = 1,
}

/// Swaps the two bytes of a 16-bit ENE register address as required by SMBus command `0x00`.
pub fn byteswap_reg(reg: u16) -> u16 {
    reg.swap_bytes()
}

/// Scales RGB colors by `brightness` (`0..=100`), pads/truncates to `led_count`,
/// and encodes bytes in the controller's hardware [`ChannelOrder`].
pub fn scale_and_encode_colors(
    colors: &[[u8; 3]],
    led_count: usize,
    brightness: u8,
    order: ChannelOrder,
) -> Vec<u8> {
    let scale = brightness.min(100) as u16;
    let mut out = Vec::with_capacity(led_count * 3);
    for idx in 0..led_count {
        let [r, g, b] = colors.get(idx).copied().unwrap_or([0, 0, 0]);
        let r_s = ((r as u16 * scale) / 100) as u8;
        let g_s = ((g as u16 * scale) / 100) as u8;
        let b_s = ((b as u16 * scale) / 100) as u8;
        match order {
            ChannelOrder::Gbr => out.extend_from_slice(&[g_s, b_s, r_s]),
            ChannelOrder::Rbg => out.extend_from_slice(&[r_s, b_s, g_s]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_byteswap_reg_swaps_16bit_bytes() {
        assert_eq!(byteswap_reg(0x8021), 0x2180);
        assert_eq!(byteswap_reg(0x1000), 0x0010);
    }

    #[test]
    fn test_scale_and_encode_colors_handles_order_brightness_and_padding() {
        let colors = [[200, 100, 50]];
        assert_eq!(
            scale_and_encode_colors(&colors, 2, 50, ChannelOrder::Gbr),
            vec![50, 25, 100, 0, 0, 0]
        );
        assert_eq!(
            scale_and_encode_colors(&colors, 1, 100, ChannelOrder::Rbg),
            vec![200, 50, 100]
        );
        assert_eq!(
            scale_and_encode_colors(&[[255, 255, 255], [1, 2, 3]], 1, 0, ChannelOrder::Gbr),
            vec![0, 0, 0]
        );
    }
}
