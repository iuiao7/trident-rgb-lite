//! High-level ENE SMBus DRAM detection and per-stick command execution.

use crate::ene::registers::{
    byteswap_reg, scale_and_encode_colors, ChannelOrder, EneDirection, EneMode,
    ENE_APPLY_VAL, ENE_CMD_READ_BYTE, ENE_CMD_SET_ADDR, ENE_CMD_WRITE_BLOCK, ENE_CMD_WRITE_BYTE,
    ENE_CONFIG_CHANNEL_V1, ENE_CONFIG_LED_COUNT, ENE_DRAM_CANDIDATE_ADDRS, ENE_DRAM_REMAP_ADDR,
    ENE_LED_CHANNEL_DRAM_3, ENE_NUM_ZONES, ENE_REG_APPLY, ENE_REG_COLORS_DIRECT_V1,
    ENE_REG_COLORS_DIRECT_V2, ENE_REG_COLORS_EFFECT_V1, ENE_REG_COLORS_EFFECT_V2,
    ENE_REG_CONFIG_TABLE, ENE_REG_DEVICE_NAME, ENE_REG_DIRECT, ENE_REG_DIRECTION,
    ENE_REG_I2C_ADDRESS, ENE_REG_MICRON_CHECK, ENE_REG_MODE, ENE_REG_SLOT_INDEX, ENE_REG_SPEED,
};
use crate::hal::{HalError, SmbusTransport};

/// Discovered ENE DRAM RGB controller representing one physical memory stick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EneDeviceInfo {
    pub port: u8,
    pub addr: u8,
    pub device_name: String,
    pub led_count: u8,
    pub supports_mode_14: bool,
    pub is_v2_layout: bool,
    pub config_table: [u8; 64],
}

impl EneDeviceInfo {
    /// Returns the base register for Direct (manual per-LED) color writes.
    pub fn direct_color_reg(&self) -> u16 {
        if self.is_v2_layout {
            ENE_REG_COLORS_DIRECT_V2
        } else {
            ENE_REG_COLORS_DIRECT_V1
        }
    }

    /// Returns the base register for Effect color writes.
    pub fn effect_color_reg(&self) -> u16 {
        if self.is_v2_layout {
            ENE_REG_COLORS_EFFECT_V2
        } else {
            ENE_REG_COLORS_EFFECT_V1
        }
    }
}

/// Parameters required to update a single RAM stick's lighting state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickApplyCommand {
    pub mode: EneMode,
    pub colors: Vec<[u8; 3]>,
    pub brightness: u8,
    /// `0..=4` where `0` is fastest and `4` is slowest.
    pub speed: u8,
    pub direction: EneDirection,
}

/// Stateless controller helper operating over any [`SmbusTransport`].
pub struct EneController;

impl EneController {
    /// Safely probes PIIX4 ports for ENE DRAM controllers, remapping `0x77` if present.
    ///
    /// Never probes DDR5 SPD/PMIC addresses (`0x50..=0x57`).
    pub fn discover<T: SmbusTransport>(
        bus: &mut T,
        ports: &[u8],
    ) -> Result<Vec<EneDeviceInfo>, HalError> {
        let mut found = Vec::new();

        for &port in ports {
            Self::remap_unassigned_sticks(bus, port)?;

            for &addr in ENE_DRAM_CANDIDATE_ADDRS {
                match bus.read_byte(port, addr) {
                    Ok(_) => {}
                    Err(HalError::NoResponse) => continue,
                    Err(e) => return Err(e),
                }
                match Self::is_micron_skip(bus, port, addr) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(HalError::NoResponse) => continue,
                    Err(e) => return Err(e),
                }
                let device_name = match Self::read_device_name(bus, port, addr) {
                    Ok(name) => name,
                    Err(HalError::NoResponse) => continue,
                    Err(e) => return Err(e),
                };
                // DDR5 ENE sticks (e.g. AUDA0-E6K5-0101) report their name at 0x1000
                // even when 0x00A0..0x00AF do not contain 0x00..0x0F.
                let is_dram =
                    device_name.starts_with("DIMM_LED") || device_name.starts_with("AUDA");
                if !is_dram {
                    continue;
                }

                let mut config_table = [0u8; 64];
                for (i, slot) in config_table.iter_mut().enumerate() {
                    *slot = Self::read_register(bus, port, addr, ENE_REG_CONFIG_TABLE + i as u16)?;
                }

                let led_count = config_table[ENE_CONFIG_LED_COUNT];
                if led_count == 0 {
                    continue;
                }

                let is_v2_layout = !matches!(
                    device_name.as_str(),
                    "LED-0116" | "DIMM_LED-0102" | "DIMM_LED-0103" | "AUMA0-E8K4-0101"
                );
                let supports_mode_14 = (0..ENE_NUM_ZONES)
                    .any(|z| config_table[ENE_CONFIG_CHANNEL_V1 + z] == ENE_LED_CHANNEL_DRAM_3);

                found.push(EneDeviceInfo {
                    port,
                    addr,
                    device_name,
                    led_count,
                    supports_mode_14,
                    is_v2_layout,
                    config_table,
                });
            }
        }

        // Deterministic ordering by (port, addr) so 内存条 1 / 内存条 2 remain stable.
        found.sort_by_key(|d| (d.port, d.addr));
        Ok(found)
    }

    fn remap_unassigned_sticks<T: SmbusTransport>(bus: &mut T, port: u8) -> Result<(), HalError> {
        let mut candidate_idx = 0usize;
        for slot in 0u8..8 {
            match bus.read_byte(port, ENE_DRAM_REMAP_ADDR) {
                Ok(_) => {}
                Err(HalError::NoResponse) => break,
                Err(e) => return Err(e),
            }

            while candidate_idx < ENE_DRAM_CANDIDATE_ADDRS.len() {
                let candidate = ENE_DRAM_CANDIDATE_ADDRS[candidate_idx];
                candidate_idx += 1;
                match bus.read_byte(port, candidate) {
                    Ok(_) => {}
                    Err(HalError::NoResponse) => {
                        Self::write_register(bus, port, ENE_DRAM_REMAP_ADDR, ENE_REG_SLOT_INDEX, slot)?;
                        Self::write_register(
                            bus,
                            port,
                            ENE_DRAM_REMAP_ADDR,
                            ENE_REG_I2C_ADDRESS,
                            candidate << 1,
                        )?;
                        break;
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }

    fn is_micron_skip<T: SmbusTransport>(
        bus: &mut T,
        port: u8,
        addr: u8,
    ) -> Result<bool, HalError> {
        let mut buf = [0u8; 6];
        for (i, b) in buf.iter_mut().enumerate() {
            *b = Self::read_register(bus, port, addr, ENE_REG_MICRON_CHECK + i as u16)?;
        }
        Ok(&buf == b"Micron")
    }

    fn read_device_name<T: SmbusTransport>(
        bus: &mut T,
        port: u8,
        addr: u8,
    ) -> Result<String, HalError> {
        let mut raw = [0u8; 16];
        for (i, b) in raw.iter_mut().enumerate() {
            *b = Self::read_register(bus, port, addr, ENE_REG_DEVICE_NAME + i as u16)?;
        }
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        Ok(String::from_utf8_lossy(&raw[..end]).trim().to_string())
    }

    /// Reads a single 16-bit ENE register while holding the port mutex.
    pub fn read_register<T: SmbusTransport>(
        bus: &mut T,
        port: u8,
        addr: u8,
        reg: u16,
    ) -> Result<u8, HalError> {
        let mut result = 0u8;
        bus.with_port_lock(port, &mut |locked| {
            locked.write_word_data(port, addr, ENE_CMD_SET_ADDR, byteswap_reg(reg))?;
            result = locked.read_byte_data(port, addr, ENE_CMD_READ_BYTE)?;
            Ok(())
        })?;
        Ok(result)
    }

    /// Writes a single 16-bit ENE register while holding the port mutex.
    pub fn write_register<T: SmbusTransport>(
        bus: &mut T,
        port: u8,
        addr: u8,
        reg: u16,
        val: u8,
    ) -> Result<(), HalError> {
        bus.with_port_lock(port, &mut |locked| {
            Self::write_reg_unlocked(locked, port, addr, reg, val)
        })
    }

    fn write_reg_unlocked(
        bus: &mut dyn SmbusTransport,
        port: u8,
        addr: u8,
        reg: u16,
        val: u8,
    ) -> Result<(), HalError> {
        bus.write_word_data(port, addr, ENE_CMD_SET_ADDR, byteswap_reg(reg))?;
        bus.write_byte_data(port, addr, ENE_CMD_WRITE_BYTE, val)
    }

    fn write_block_unlocked(
        bus: &mut dyn SmbusTransport,
        port: u8,
        addr: u8,
        base_reg: u16,
        data: &[u8],
    ) -> Result<(), HalError> {
        // OpenRGB limits ENE SMBus blocks to 3 bytes (1 LED) for reliability across chipsets.
        for (idx, chunk) in data.chunks(3).enumerate() {
            let reg = base_reg + (idx * 3) as u16;
            bus.write_word_data(port, addr, ENE_CMD_SET_ADDR, byteswap_reg(reg))?;
            if bus.write_block_data(port, addr, ENE_CMD_WRITE_BLOCK, chunk).is_err() {
                for (offset, &byte) in chunk.iter().enumerate() {
                    Self::write_reg_unlocked(bus, port, addr, reg + offset as u16, byte)?;
                }
            }
        }
        Ok(())
    }

    /// Applies a [`StickApplyCommand`] to one stick atomically under the SMBus lock.
    pub fn apply_stick<T: SmbusTransport>(
        bus: &mut T,
        dev: &EneDeviceInfo,
        cmd: &StickApplyCommand,
        order: ChannelOrder,
    ) -> Result<(), HalError> {
        let port = dev.port;
        let addr = dev.addr;
        let direct_reg = dev.direct_color_reg();
        let effect_reg = dev.effect_color_reg();
        let led_count = dev.led_count as usize;

        bus.with_port_lock(port, &mut |locked| {
            match cmd.mode {
                EneMode::Off => {
                    Self::write_reg_unlocked(locked, port, addr, ENE_REG_DIRECT, 0)?;
                    Self::write_reg_unlocked(locked, port, addr, ENE_REG_MODE, 0)?;
                    Self::write_reg_unlocked(locked, port, addr, ENE_REG_APPLY, ENE_APPLY_VAL)?;
                }
                EneMode::Direct => {
                    let encoded =
                        scale_and_encode_colors(&cmd.colors, led_count, cmd.brightness, order);
                    Self::write_reg_unlocked(locked, port, addr, ENE_REG_DIRECT, 1)?;
                    Self::write_block_unlocked(locked, port, addr, direct_reg, &encoded)?;
                    Self::write_reg_unlocked(locked, port, addr, ENE_REG_APPLY, ENE_APPLY_VAL)?;
                }
                mode => {
                    let mode_byte = mode.register_value().unwrap_or(5);
                    Self::write_reg_unlocked(locked, port, addr, ENE_REG_DIRECT, 0)?;
                    if mode.uses_custom_colors() {
                        let encoded =
                            scale_and_encode_colors(&cmd.colors, led_count, cmd.brightness, order);
                        Self::write_block_unlocked(locked, port, addr, effect_reg, &encoded)?;
                    }
                    Self::write_reg_unlocked(locked, port, addr, ENE_REG_MODE, mode_byte)?;
                    Self::write_reg_unlocked(
                        locked,
                        port,
                        addr,
                        ENE_REG_SPEED,
                        cmd.speed.min(4),
                    )?;
                    Self::write_reg_unlocked(
                        locked,
                        port,
                        addr,
                        ENE_REG_DIRECTION,
                        cmd.direction as u8,
                    )?;
                    Self::write_reg_unlocked(locked, port, addr, ENE_REG_APPLY, ENE_APPLY_VAL)?;
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ene::registers::*;
    use std::collections::{BTreeMap, HashMap};

    #[derive(Default)]
    struct MockSmbus {
        devices: HashMap<(u8, u8), BTreeMap<u16, u8>>,
        unmapped_0x77: Vec<(u8, u8, BTreeMap<u16, u8>)>,
        touched_addrs: Vec<(u8, u8)>,
        ops_log: Vec<String>,
    }

    impl MockSmbus {
        fn make_ene_regs(name: &str, led_count: u8) -> BTreeMap<u16, u8> {
            let mut m = BTreeMap::new();
            for offset in 0..=0x0Fu16 {
                m.insert(0xA0 + offset, offset as u8);
            }
            for (i, b) in name.bytes().take(15).enumerate() {
                m.insert(ENE_REG_DEVICE_NAME + i as u16, b);
            }
            m.insert(ENE_REG_DEVICE_NAME + 15, 0);
            m.insert(ENE_REG_CONFIG_TABLE + ENE_CONFIG_LED_COUNT as u16, led_count);
            m
        }
    }

    impl SmbusTransport for MockSmbus {
        fn quick_write(&mut self, port: u8, addr: u8) -> Result<(), HalError> {
            self.touched_addrs.push((port, addr));
            if self.devices.contains_key(&(port, addr))
                || (addr == ENE_DRAM_REMAP_ADDR
                    && self.unmapped_0x77.iter().any(|(p, _, _)| *p == port))
            {
                Ok(())
            } else {
                Err(HalError::NoResponse)
            }
        }

        fn read_byte(&mut self, port: u8, addr: u8) -> Result<u8, HalError> {
            self.quick_write(port, addr)?;
            Ok(0)
        }

        fn read_byte_data(&mut self, port: u8, addr: u8, cmd: u8) -> Result<u8, HalError> {
            self.touched_addrs.push((port, addr));
            if cmd == ENE_CMD_READ_BYTE {
                let regs = self.devices.get(&(port, addr)).ok_or(HalError::NoResponse)?;
                let ptr = regs.get(&0xFFFF).copied().unwrap_or(0) as u16
                    | ((regs.get(&0xFFFE).copied().unwrap_or(0) as u16) << 8);
                return Ok(regs.get(&ptr).copied().unwrap_or(0));
            }
            let regs = self.devices.get(&(port, addr)).ok_or(HalError::NoResponse)?;
            Ok(regs.get(&(cmd as u16)).copied().unwrap_or(0))
        }

        fn write_byte_data(&mut self, port: u8, addr: u8, cmd: u8, val: u8) -> Result<(), HalError> {
            self.touched_addrs.push((port, addr));
            if addr == ENE_DRAM_REMAP_ADDR && cmd == ENE_CMD_WRITE_BYTE {
                let is_addr_reg = self
                    .unmapped_0x77
                    .iter()
                    .find(|(p, _, _)| *p == port)
                    .map(|(_, _, regs)| {
                        let ptr = regs.get(&0xFFFF).copied().unwrap_or(0) as u16
                            | ((regs.get(&0xFFFE).copied().unwrap_or(0) as u16) << 8);
                        ptr == ENE_REG_I2C_ADDRESS
                    })
                    .unwrap_or(false);
                if is_addr_reg {
                    if let Some(pos) = self.unmapped_0x77.iter().position(|(p, _, _)| *p == port) {
                        let (_, _, mut regs) = self.unmapped_0x77.remove(pos);
                        let target = val >> 1;
                        regs.insert(ENE_REG_I2C_ADDRESS, val);
                        self.devices.insert((port, target), regs);
                        return Ok(());
                    }
                }
                return Ok(());
            }
            let regs = self.devices.get_mut(&(port, addr)).ok_or(HalError::NoResponse)?;
            if cmd == ENE_CMD_WRITE_BYTE {
                let ptr = regs.get(&0xFFFF).copied().unwrap_or(0) as u16
                    | ((regs.get(&0xFFFE).copied().unwrap_or(0) as u16) << 8);
                regs.insert(ptr, val);
                self.ops_log
                    .push(format!("W {addr:#04X} reg={ptr:#06X} val={val:#04X}"));
            }
            Ok(())
        }

        fn write_word_data(&mut self, port: u8, addr: u8, cmd: u8, val: u16) -> Result<(), HalError> {
            self.touched_addrs.push((port, addr));
            if cmd == ENE_CMD_SET_ADDR {
                let reg = byteswap_reg(val);
                if let Some(regs) = self.devices.get_mut(&(port, addr)) {
                    regs.insert(0xFFFF, (reg & 0xFF) as u8);
                    regs.insert(0xFFFE, (reg >> 8) as u8);
                    return Ok(());
                }
                if addr == ENE_DRAM_REMAP_ADDR {
                    if let Some((_, _, regs)) = self.unmapped_0x77.iter_mut().find(|(p, _, _)| *p == port) {
                        regs.insert(0xFFFF, (reg & 0xFF) as u8);
                        regs.insert(0xFFFE, (reg >> 8) as u8);
                        return Ok(());
                    }
                }
            }
            Err(HalError::NoResponse)
        }

        fn write_block_data(&mut self, port: u8, addr: u8, cmd: u8, data: &[u8]) -> Result<(), HalError> {
            self.touched_addrs.push((port, addr));
            if cmd != ENE_CMD_WRITE_BLOCK {
                return Err(HalError::NoResponse);
            }
            let regs = self.devices.get_mut(&(port, addr)).ok_or(HalError::NoResponse)?;
            let base = regs.get(&0xFFFF).copied().unwrap_or(0) as u16
                | ((regs.get(&0xFFFE).copied().unwrap_or(0) as u16) << 8);
            for (i, &b) in data.iter().enumerate() {
                regs.insert(base + i as u16, b);
            }
            self.ops_log
                .push(format!("WB {addr:#04X} reg={base:#06X} len={}", data.len()));
            Ok(())
        }
    }

    #[test]
    fn test_discover_remaps_0x77_skips_spd_and_micron() {
        let mut bus = MockSmbus::default();
        bus.unmapped_0x77
            .push((0, 0, MockSmbus::make_ene_regs("AUDA0-E6K5-0101", 8)));
        bus.unmapped_0x77
            .push((0, 1, MockSmbus::make_ene_regs("AUDA0-E6K5-0101", 8)));

        let mut micron = MockSmbus::make_ene_regs("DIMM_LED-0102", 8);
        for (i, b) in b"Micron".iter().enumerate() {
            micron.insert(ENE_REG_MICRON_CHECK + i as u16, *b);
        }
        bus.devices.insert((0, 0x72), micron);

        let found = EneController::discover(&mut bus, &[0]).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].addr, 0x70);
        assert_eq!(found[1].addr, 0x71);
        assert_eq!(found[0].led_count, 8);
        assert!(found[0].is_v2_layout);
        // Never touch DDR5 SPD/PMIC addresses 0x50..=0x57
        assert!(!bus.touched_addrs.iter().any(|(_, a)| (0x50..=0x57).contains(a)));
    }

    #[test]
    fn test_discover_ddr5_auda0_without_0xa0_sequence() {
        let mut bus = MockSmbus::default();
        let mut ddr5 = MockSmbus::make_ene_regs("AUDA0-E6K5-0101", 8);
        ddr5.insert(0x00A0, 0xFE);
        ddr5.insert(0x00A1, 0x90);
        bus.devices.insert((0, 0x71), ddr5.clone());
        bus.devices.insert((0, 0x73), ddr5);

        let found = EneController::discover(&mut bus, &[0]).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].addr, 0x71);
        assert_eq!(found[1].addr, 0x73);
        assert_eq!(found[0].led_count, 8);
    }

    #[test]
    fn test_discover_propagates_bus_busy_during_name_read() {
        struct FailOnReadBus;
        impl SmbusTransport for FailOnReadBus {
            fn quick_write(&mut self, _port: u8, _addr: u8) -> Result<(), HalError> {
                Err(HalError::NoResponse)
            }
            fn read_byte(&mut self, _port: u8, addr: u8) -> Result<u8, HalError> {
                if addr == 0x71 {
                    Ok(0)
                } else {
                    Err(HalError::NoResponse)
                }
            }
            fn read_byte_data(&mut self, _port: u8, _addr: u8, _cmd: u8) -> Result<u8, HalError> {
                Err(HalError::BusBusy)
            }
            fn write_byte_data(&mut self, _port: u8, _addr: u8, _cmd: u8, _val: u8) -> Result<(), HalError> {
                Ok(())
            }
            fn write_word_data(&mut self, _port: u8, _addr: u8, _cmd: u8, _val: u16) -> Result<(), HalError> {
                Err(HalError::BusBusy)
            }
            fn write_block_data(&mut self, _port: u8, _addr: u8, _cmd: u8, _data: &[u8]) -> Result<(), HalError> {
                Ok(())
            }
        }

        let mut bus = FailOnReadBus;
        let err = EneController::discover(&mut bus, &[0]).unwrap_err();
        assert_eq!(err, HalError::BusBusy);
    }

    #[test]
    fn test_apply_stick_direct_and_effect_sequences() {
        let mut bus = MockSmbus::default();
        bus.devices
            .insert((0, 0x70), MockSmbus::make_ene_regs("AUDA0-E6K5-0101", 2));
        let dev = EneDeviceInfo {
            port: 0,
            addr: 0x70,
            device_name: "AUDA0-E6K5-0101".into(),
            led_count: 2,
            supports_mode_14: true,
            is_v2_layout: true,
            config_table: [0; 64],
        };

        let direct_cmd = StickApplyCommand {
            mode: EneMode::Direct,
            colors: vec![[255, 0, 0], [0, 255, 0]],
            brightness: 100,
            speed: 2,
            direction: EneDirection::Forward,
        };
        EneController::apply_stick(&mut bus, &dev, &direct_cmd, ChannelOrder::Gbr).unwrap();
        assert_eq!(bus.devices[&(0, 0x70)].get(&ENE_REG_DIRECT), Some(&1));
        assert_eq!(bus.devices[&(0, 0x70)].get(&ENE_REG_COLORS_DIRECT_V2), Some(&0));
        assert_eq!(
            bus.devices[&(0, 0x70)].get(&(ENE_REG_COLORS_DIRECT_V2 + 2)),
            Some(&255)
        );
        assert_eq!(bus.devices[&(0, 0x70)].get(&ENE_REG_APPLY), Some(&ENE_APPLY_VAL));

        let fx_cmd = StickApplyCommand {
            mode: EneMode::Rainbow,
            colors: vec![[0, 0, 0]; 2],
            brightness: 100,
            speed: 1,
            direction: EneDirection::Reverse,
        };
        EneController::apply_stick(&mut bus, &dev, &fx_cmd, ChannelOrder::Gbr).unwrap();
        assert_eq!(bus.devices[&(0, 0x70)].get(&ENE_REG_DIRECT), Some(&0));
        assert_eq!(bus.devices[&(0, 0x70)].get(&ENE_REG_MODE), Some(&5));
        assert_eq!(bus.devices[&(0, 0x70)].get(&ENE_REG_SPEED), Some(&1));
        assert_eq!(bus.devices[&(0, 0x70)].get(&ENE_REG_DIRECTION), Some(&1));
    }
}
