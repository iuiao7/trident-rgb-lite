# TridentRGB Lite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a portable, ultra-low-resource pure-Rust Windows app (`TridentRGB Lite`) that replaces `G.Skill Trident Z Lighting Control` and `ENE_DRAM_RGB_AIO` by controlling the user's two G.Skill DDR5 sticks directly via `PawnIO` + `SmbusPIIX4.bin`.

**Architecture:** Clean layered Rust desktop application with a mockable `SmbusTransport` HAL (`PawnIOLib.dll` + `SmbusPIIX4.bin` protected by `Global\Access_SMBUS.HTP.Method`), an ENE SMBus DRAM protocol controller supporting per-stick independent configurations and hardware probing, portable `config.json` persistence with 4 profiles + global `LED OFF`, Task Scheduler elevated silent auto-start, and a lightweight Win32 tray + on-demand `eframe`/`egui` Chinese UI that suspends rendering when minimized to tray for ~0% idle CPU.

**Tech Stack:** Rust MSVC (`cargo`/`rustc`), `windows` (Win32 APIs, Mutex, ShellExecute, PowerBroadcast, Tray), `libloading`, `serde` + `serde_json`, `eframe` / `egui` (with `winit` tray/window lifecycle or `tray-icon`), `clap`, official signed `SmbusPIIX4.bin` from `namazso/PawnIO.Modules`.

**Spec:** [docs/superpowers/specs/2026-12-12-trident-rgb-lite-design.md](../specs/2026-12-12-trident-rgb-lite-design.md)

## Global Constraints

- **Target Host:** `ASUSTeK COMPUTER INC. ROG STRIX B850-G GAMING WIFI S` (AMD AM5 / PIIX4 SMBus `0x1022:0x790B` at `0x0B00`/`0x0B20`) + 2 × G.Skill DDR5 `F5-6000J2836G16G`.
- **Zero G.Skill Dependency:** Must run with `G.Skill Trident Z Lighting Control` and `ENE_DRAM_RGB_AIO` uninstalled.
- **Portable Folder Bundle:** `dist/` contains `TridentRgbLite.exe`, `PawnIOLib.dll`, official signed `SmbusPIIX4.bin` (never unsigned), and `config.json` in exe directory; no installer.
- **SMBus Safety:** Never write to SPD/PMIC addresses (`0x50–0x57`). Only probe ENE addresses (`0x77` remap and `[0x70..0x76, 0x4F, 0x66, 0x67, 0x39..0x3D]`), and always hold `Global\Access_SMBUS.HTP.Method` around `ioctl_piix4_port_sel` + `ioctl_smbus_xfer`, restoring the previous PIIX4 port afterward.
- **Code & Documentation Integrity:** Every module, public struct/enum, and hardware register sequence must carry clear docstrings and why-comments; no duplicated logic across stick/LED loops.
- **Phase 0 Gate:** Run hardware probe (`--probe` + Red/Green/Blue channel verification) on actual hardware before locking `ChannelOrder` and supported mode list in the GUI.

## Review Focus

1. `Global\Access_SMBUS.HTP.Method` mutex returns `WAIT_ABANDONED` (previous holder crashed) or `WAIT_TIMEOUT` (HWiNFO64 holds bus) -> must handle `WAIT_ABANDONED` safely without failing and report clear `BusBusy` timeout on `WAIT_TIMEOUT` (pinned in Task 2).
2. `config.json` is corrupted, truncated, or missing fields -> `AppConfig::load_or_default` must fall back cleanly to valid defaults rather than crashing `--apply-silent` at logon (pinned in Task 4).
3. `per_led_colors.len()` differs from hardware `led_count` or `brightness` is clamped at `0`/`100` -> `scale_and_encode_colors` must pad/truncate safely without out-of-bounds panic (pinned in Task 3).
4. `PawnIOLib.dll` or `SmbusPIIX4.bin` is missing, or process is non-elevated -> HAL must return typed Chinese-friendly errors (`DllNotFound`, `ModuleMissing`, `AdminRequired`, `ServiceUnavailable`) instead of crashing at load time (pinned in Task 2).
5. Switching `配置 1~4` while global `led_off == true`, or toggling `sync_sticks` from `false` to `true` before clicking `应用` -> switching profiles clears `led_off`, and `重置` restores stick 1's independent config cleanly (pinned in Task 4 & Task 7).

---

## File Structure

- `Cargo.toml` — Dependencies, release size/performance flags (`opt-level = "z"`, `lto = true`, `strip = true`), binary `TridentRgbLite`.
- `build.rs` — Embeds `asInvoker` Windows manifest and optional app icon resource.
- `src/lib.rs` — Exposes testable library modules (`hal`, `ene`, `config`, `startup`, `app_state`).
- `src/main.rs` — CLI parser (`--probe`, `--test-color`, `--test-mode`, `--apply-silent`), runtime UAC elevation helper for interactive runs, error dialogs, launches tray/UI or silent apply.
- `src/hal/mod.rs` — `SmbusTransport` trait, `SmbusProtocol` enum, `HalError` enum (with Chinese user-facing messages).
- `src/hal/pawnio.rs` — Dynamic `PawnIOLib.dll` loader (`libloading`), RAII `PawnIoSession`, named mutex guard (`Global\Access_SMBUS.HTP.Method`), `SmbusPIIX4.bin` IOCTL marshaling (`ioctl_identity`, `ioctl_piix4_port_sel`, `ioctl_smbus_xfer`), and `PawnIoSmbus` implementing `SmbusTransport`.
- `src/ene/mod.rs` — Re-exports `registers` and `controller`.
- `src/ene/registers.rs` — ENE register addresses (`0x1000`, `0x1030`, `0x1C00`, `0x8000`/`0x8100`, `0x8010`/`0x8160`, `0x8020..0x8023`, `0x80A0`, `0x80F8..0x80F9`), mode IDs (`0..14`, Direct), `ChannelOrder` (`Gbr` / `Rbg`), brightness scaling & packet encoding helpers.
- `src/ene/controller.rs` — `EneDramController<T: SmbusTransport>`: safe ENE detection (`0x77` remap + `0xA0..0xAF` + `0x1000` + `0x1030 != "Micron"`), `read_info`, `apply_stick_config`, `set_off`.
- `src/config.rs` — `AppConfig`, `ProfileConfig`, `StickConfig`, `LightMode`, `Direction`, portable exe-dir path resolution, atomic load/save/reset.
- `src/startup.rs` — Windows Task Scheduler `\TridentRgbLite\AutoApply` registration/query/removal (`schtasks.exe` with `CREATE_NO_WINDOW`) and boot retry loop for `--apply-silent`.
- `src/probe.rs` — Phase 0 diagnostic CLI (`--probe`, `--test-color`, `--test-mode`) printing PIIX4 identity, discovered ENE addresses, device names, config tables, LED counts, and interactive RGB/mode tests.
- `src/app_state.rs` — Pure UI/tray state machine (debounced preview state, dirty tracking, `apply`, `reset`, `restore_default_rainbow`, `switch_profile`, `toggle_led_off`, `sync_sticks` behavior).
- `src/tray.rs` — Win32 tray icon (`tray-icon`) + hidden message window for `WM_POWERBROADCAST` sleep-wake recovery and quick menu (`打开主窗口`, `配置 1~4`, `一键关灯`, `退出`).
- `src/ui.rs` — Lightweight Simplified Chinese `eframe`/`egui` window (spawned/shown on demand and closed/suspended when minimized to tray for ~0% idle CPU), Chinese font loading (`msyh.ttc`/`simhei.ttf`), top bar, stick tabs + `同步两条内存`, mode selector, LED strip + `同步所有灯珠`, RGB/HEX/swatches, brightness/speed/direction, startup/tray options.
- `scripts/package-dist.ps1` — Builds release binary, copies `PawnIOLib.dll` and verified `SmbusPIIX4.bin` into `dist/`.

---

### Task 1: Project Scaffold, Manifest, and Portable Packaging Setup

**Files:**
- Create: `C:\Users\Shawn\.gemini\antigravity\scratch\trident-rgb-lite\Cargo.toml`
- Create: `C:\Users\Shawn\.gemini\antigravity\scratch\trident-rgb-lite\build.rs`
- Create: `C:\Users\Shawn\.gemini\antigravity\scratch\trident-rgb-lite\src\lib.rs`
- Create: `C:\Users\Shawn\.gemini\antigravity\scratch\trident-rgb-lite\src\main.rs`
- Create: `C:\Users\Shawn\.gemini\antigravity\scratch\trident-rgb-lite\scripts\package-dist.ps1`
- Fetch: official signed `SmbusPIIX4.bin` from `namazso/PawnIO.Modules` GitHub release into `assets\SmbusPIIX4.bin` (verifying SHA-256 against release metadata).

**Interfaces:**
- Produces: `crate::hal`, `crate::ene`, `crate::config`, `crate::startup`, `crate::app_state` module stubs and buildable binary `TridentRgbLite.exe`.

- [ ] **Step 1: Initialize git repo and `Cargo.toml` in `C:\Users\Shawn\.gemini\antigravity\scratch\trident-rgb-lite`**

Set up `Cargo.toml` with `name = "trident_rgb_lite"`, `[[bin]] name = "TridentRgbLite"`, dependencies (`clap`, `libloading`, `serde`, `serde_json`, `eframe`, `tray-icon`, `windows` with `Win32_Foundation`, `Win32_System_Threading`, `Win32_System_Diagnostics_ToolHelp`, `Win32_Security`, `Win32_UI_Shell`, `Win32_UI_WindowsAndMessaging`, `Win32_System_Power`), and size-optimized `[profile.release]`.

- [ ] **Step 2: Write `build.rs` and `src/lib.rs` + minimal `src/main.rs` (`--help` check)**

Ensure `build.rs` embeds an `asInvoker` manifest (so CLI/tests run cleanly without forced OS elevation, while interactive UI checks admin rights and elevates via `ShellExecuteW("runas")` when needed).

- [ ] **Step 3: Download official signed `SmbusPIIX4.bin` from `namazso/PawnIO.Modules` latest release into `assets\SmbusPIIX4.bin`**

Verify file size > 0 and SHA-256 matches GitHub release asset checksum. Write `scripts/package-dist.ps1` to assemble `dist/`.

- [ ] **Step 4: Run `cargo check` and `cargo test`**

Run: `cargo test` inside `C:\Users\Shawn\.gemini\antigravity\scratch\trident-rgb-lite`
Expected: PASS (0 errors, binary compiles).

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml build.rs src/lib.rs src/main.rs scripts/package-dist.ps1 assets/SmbusPIIX4.bin
git commit -m "chore: scaffold TridentRGB Lite project and signed SmbusPIIX4 asset"
```

---

### Task 2: HAL (`hal_pawnio`) — `PawnIOLib` Loader, Mutex Guard, and `SmbusPIIX4` Transport

**Files:**
- Create: `src/hal/mod.rs`
- Create: `src/hal/pawnio.rs`
- Modify: `src/lib.rs` (export `pub mod hal;`)

**Interfaces:**
- Consumes: `PawnIOLib.dll` (`pawnio_version`, `pawnio_open`, `pawnio_load`, `pawnio_execute`, `pawnio_close`) and `SmbusPIIX4.bin`.
- Produces:
  - `pub trait SmbusTransport` (`quick_write(&mut self, port: u8, addr: u8) -> Result<(), HalError>`, `read_byte(&mut self, port: u8, addr: u8) -> Result<u8, HalError>`, `read_byte_data(&mut self, port: u8, addr: u8, cmd: u8) -> Result<u8, HalError>`, `write_byte_data(&mut self, port: u8, addr: u8, cmd: u8, val: u8) -> Result<(), HalError>`, `write_word_data(&mut self, port: u8, addr: u8, cmd: u8, val: u16) -> Result<(), HalError>`, `write_block_data(&mut self, port: u8, addr: u8, cmd: u8, data: &[u8]) -> Result<(), HalError>`)
  - `pub enum HalError` (`DllNotFound`, `ModuleMissing`, `AdminRequired`, `ServiceUnavailable`, `BusBusy`, `NoResponse`, `IoFailed(String)`) with `.user_message_zh() -> &'static str`
  - `pub struct PawnIoSmbus` implementing `SmbusTransport`, `PawnIoSmbus::open(module_path: &Path) -> Result<Self, HalError>`, `PawnIoSmbus::identity(&mut self) -> Result<Piix4Identity, HalError>`
  - Pure marshaling helpers `build_xfer_simple_in`, `build_xfer_block_in` (testable without hardware).

- [ ] **Step 1: Write failing unit tests in `src/hal/pawnio.rs` for IOCTL marshaling, missing DLL/module errors, and `WAIT_ABANDONED` mutex policy**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_marshal_write_word_data_matches_piix4_layout() {
        let buf = build_xfer_simple_in(0x70, I2C_SMBUS_WRITE, 0x00, I2C_SMBUS_WORD_DATA, 0x0010);
        assert_eq!(buf, [0x70, 0, 0x00, 3, 0x0010]);
    }

    #[test]
    fn test_marshal_block_write_packs_length_and_bytes_le() {
        let buf = build_xfer_block_in(0x70, 0x03, &[0x11, 0x22, 0x33]).unwrap();
        // in[0..4] = [addr, write(0), cmd(0x03), block(5)]
        assert_eq!(&buf[0..4], &[0x70, 0, 0x03, 5]);
        // in[4] packs [len=3, 0x11, 0x22, 0x33, ...] little-endian
        assert_eq!(buf[4] & 0xFF, 3);
        assert_eq!((buf[4] >> 8) & 0xFF, 0x11);
        assert_eq!((buf[4] >> 16) & 0xFF, 0x22);
        assert_eq!((buf[4] >> 24) & 0xFF, 0x33);
    }

    #[test]
    fn test_missing_module_returns_module_missing_error() {
        let err = PawnIoSmbus::open(Path::new("nonexistent_SmbusPIIX4.bin")).unwrap_err();
        assert!(matches!(err, HalError::ModuleMissing | HalError::DllNotFound | HalError::AdminRequired));
        assert!(!err.user_message_zh().is_empty());
    }

    #[test]
    fn test_mutex_wait_status_accepts_abandoned_and_rejects_timeout() {
        assert!(is_mutex_acquired(0x0000_0000)); // WAIT_OBJECT_0
        assert!(is_mutex_acquired(0x0000_0080)); // WAIT_ABANDONED
        assert!(!is_mutex_acquired(0x0000_0102)); // WAIT_TIMEOUT
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test hal::`
Expected: FAIL (`hal` module not implemented).

- [ ] **Step 3: Implement `src/hal/mod.rs` and `src/hal/pawnio.rs`**

Implement:
- `SmbusTransport` trait and `HalError` in `src/hal/mod.rs`.
- `PawnIoLib` dynamic FFI (`pawnio_open`, `pawnio_load`, `pawnio_execute`, `pawnio_close`) loading from exe directory first, then `C:\Program Files\PawnIO\PawnIOLib.dll`.
- `NamedMutexGuard` acquiring `Global\Access_SMBUS.HTP.Method` (creating/opening with default security, treating `WAIT_OBJECT_0` and `WAIT_ABANDONED` as acquired, releasing in `Drop`).
- `PawnIoSmbus` executing `ioctl_piix4_port_sel` (saving & restoring prior port in a RAII guard) and `ioctl_smbus_xfer` mapped to `SmbusPIIX4.p` constants (`I2C_SMBUS_QUICK=0`, `BYTE=1`, `BYTE_DATA=2`, `WORD_DATA=3`, `BLOCK_DATA=5`).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test hal::`
Expected: PASS (4+ tests green).

- [ ] **Step 5: Commit**

```bash
git add src/lib.rs src/hal/mod.rs src/hal/pawnio.rs
git commit -m "feat(hal): add PawnIO SMBus PIIX4 transport with mutex arbitration"
```

---

### Task 3: ENE SMBus DRAM Controller (`ene_dram`) — Protocol, Safe Discovery, and Per-Stick Control

**Files:**
- Create: `src/ene/mod.rs`
- Create: `src/ene/registers.rs`
- Create: `src/ene/controller.rs`
- Modify: `src/lib.rs` (export `pub mod ene;`)

**Interfaces:**
- Consumes: `crate::hal::{SmbusTransport, HalError}`.
- Produces:
  - `pub enum ChannelOrder { Gbr, Rbg }`
  - `pub enum EneMode` (Off, Static, Breathing, Flashing, SpectrumCycle, Rainbow, SpectrumCycleBreathing, ChaseFade, SpectrumCycleChaseFade, Chase, SpectrumCycleChase, Wave, ChaseRainbowPulse, RandomFlicker, DoubleFade, Direct)
  - `pub enum EneDirection { Forward, Reverse }`
  - `pub struct EneDeviceInfo { pub port: u8, pub addr: u8, pub device_name: String, pub led_count: u8, pub supports_mode_14: bool, pub is_v2_layout: bool }`
  - `pub struct EneController<T: SmbusTransport>` with:
    - `discover(bus: &mut T, order: ChannelOrder) -> Result<Vec<EneDeviceInfo>, HalError>` (remaps `0x77` across safe ENE candidate list `[0x70..=0x76, 0x4F, 0x66, 0x67, 0x39..=0x3D]`, never touching `0x50..=0x57`; verifies `0xA0..=0xAF`, skips `"Micron"` at `0x1030`, reads `0x1000` device name and `0x1C00` config table)
    - `read_register(bus: &mut T, port: u8, addr: u8, reg: u16) -> Result<u8, HalError>`
    - `write_register(bus: &mut T, port: u8, addr: u8, reg: u16, val: u8) -> Result<(), HalError>`
    - `apply_stick(bus: &mut T, dev: &EneDeviceInfo, cmd: &StickApplyCommand, order: ChannelOrder) -> Result<(), HalError>`
    - Pure helper `scale_and_encode_colors(colors: &[[u8; 3]], led_count: usize, brightness: u8, order: ChannelOrder) -> Vec<u8>`

- [ ] **Step 1: Write failing unit tests in `src/ene/registers.rs` and `src/ene/controller.rs` using a `MockSmbus` struct**

Include tests for:
- `byteswap_reg(0x8021) == 0x2180`.
- `scale_and_encode_colors` with `Gbr` vs `Rbg`, `brightness = 0`, `brightness = 50`, and `colors.len() < led_count` / `colors.len() > led_count` (Review Focus #3).
- `discover` on `MockSmbus` ensuring `0x50..=0x57` are **never** touched, `0x77` remaps two sticks to `0x70` and `0x71`, `"Micron"` at `0x1030` is skipped, and `led_count` is parsed from `config_table[0x02]`.
- `apply_stick` verifying exact SMBus sequence for Direct mode (`ENE_REG_DIRECT = 1`, color block at `direct_reg`, `ENE_REG_APPLY = 0x01`) vs Effect mode (`ENE_REG_DIRECT = 0`, optional effect colors, `MODE`, `SPEED`, `DIRECTION`, `APPLY = 0x01`).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test ene::`
Expected: FAIL (`ene` module not implemented).

- [ ] **Step 3: Implement `src/ene/mod.rs`, `src/ene/registers.rs`, and `src/ene/controller.rs`**

Use OpenRGB-verified register addresses (`0x1000`, `0x1030`, `0x1C00`, `0x8000`/`0x8100`, `0x8010`/`0x8160`, `0x8020..0x8023`, `0x80A0`, `0x80F8..0x80F9`) and 3-byte chunked writes with byte-write fallback on block failure.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test ene::`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/lib.rs src/ene/mod.rs src/ene/registers.rs src/ene/controller.rs
git commit -m "feat(ene): implement ENE SMBus DRAM protocol, safe discovery, and mock tests"
```

---

### Task 4: Phase 0 Hardware Verification Gate (`--probe`, `--test-color`, `--test-mode`)

**Files:**
- Create: `src/probe.rs`
- Modify: `src/main.rs` (wire `--probe`, `--test-color`, `--test-mode`, and runtime elevation check)

**Interfaces:**
- Consumes: `crate::hal::pawnio::PawnIoSmbus`, `crate::ene::controller::EneController`, `crate::ene::registers::ChannelOrder`.
- Produces: `pub fn run_probe(...)`, `pub fn run_test_color(...)`, `pub fn run_test_mode(...)` CLI diagnostic commands.

- [ ] **Step 1: Implement `src/probe.rs` and wire CLI flags in `src/main.rs`**

Add `--probe` (prints PIIX4 identity, scans port 0 & 1 safely, dumps each discovered ENE stick's port, SMBus addr, `device_name`, `led_count`, raw 64-byte `config_table`, `supports_mode_14`, and current mode/speed/direction registers), `--test-color <stick_idx> <r> <g> <b> [--order gbr|rbg]`, and `--test-mode <stick_idx> <mode_id>`.

- [ ] **Step 2: Build release/debug binary and run `--probe` on the user's real machine (via elevated run / user confirmation if UAC needed)**

Run: `cargo build` and execute `TridentRgbLite.exe --probe` with `SmbusPIIX4.bin` present next to the exe.
Verify: Two G.Skill DDR5 sticks are discovered cleanly with zero SPD/PMIC writes, exact `device_name`, `led_count`, and layout (`v1` vs `v2`) observed.

- [ ] **Step 3: Visually verify Red / Green / Blue channel order & mode IDs on real sticks with the user**

Run `--test-color` for pure Red `(255,0,0)` and Green `(0,255,0)` and confirm with the user which `ChannelOrder` (`Gbr` or `Rbg`) displays true Red/Green on Stick 1 and Stick 2 independently, plus test `Rainbow` / `Breathing` / `Off`. Lock the verified `VERIFIED_CHANNEL_ORDER` (and any DDR5-specific quirks observed) in `src/ene/registers.rs`!

- [ ] **Step 4: Commit verified hardware constants & probe tool**

```bash
git add src/probe.rs src/main.rs src/ene/registers.rs
git commit -m "feat(probe): add Phase 0 hardware diagnostic CLI and lock verified DDR5 constants"
```

---

### Task 5: Portable Configuration (`config.rs`) and Application State Machine (`app_state.rs`)

**Files:**
- Create: `src/config.rs`
- Create: `src/app_state.rs`
- Modify: `src/lib.rs` (export `pub mod config; pub mod app_state;`)

**Interfaces:**
- Consumes: `crate::ene::registers::{EneMode, EneDirection}`.
- Produces:
  - `pub struct AppConfig` (`active_profile: usize`, `led_off: bool`, `auto_start: bool`, `startup_exit_after_apply: bool`, `minimize_to_tray_on_close: bool`, `profiles: [ProfileConfig; 4]`)
  - `pub struct ProfileConfig` (`pub name: String`, `pub sync_sticks: bool`, `pub sticks: Vec<StickConfig>`)
  - `pub struct StickConfig` (`pub mode: EneMode`, `pub colors: Vec<[u8; 3]>`, `pub sync_leds_to_first: bool`, `pub brightness: u8`, `pub speed: u8`, `pub direction: EneDirection`)
  - `AppConfig::load_or_default(path: &Path) -> AppConfig` (never panics on corrupt JSON; falls back to valid defaults and clamps indices)
  - `AppConfig::save_atomic(path: &Path) -> std::io::Result<()>`
  - `pub struct AppState` managing `saved: AppConfig`, `draft: AppConfig`, `selected_stick: usize`, `dirty: bool`, `debounce_deadline: Option<Instant>`, with methods: `select_profile(&mut self, idx: usize)`, `toggle_led_off(&mut self)`, `set_sync_sticks(&mut self, sync: bool)`, `apply(&mut self, config_path: &Path)`, `reset(&mut self)`, `restore_default_rainbow(&mut self)`, `effective_stick_config(&self, stick_idx: usize) -> &StickConfig`.

- [ ] **Step 1: Write failing unit tests in `src/config.rs` and `src/app_state.rs`**

Include tests for:
- Corrupt JSON / empty file / out-of-range `active_profile = 99` -> returns valid default `AppConfig` with 4 profiles (Review Focus #2).
- `save_atomic` + `load_or_default` round-trip preserves independent stick 0 & stick 1 configs.
- Review Focus #5: When `led_off == true`, calling `select_profile(1)` sets `led_off = false` and switches `active_profile = 1` without mutating profile 0's colors; toggling `sync_sticks = true` causes `effective_stick_config(1)` to reflect `sticks[0]` while keeping `sticks[1]` intact until `apply()` (or `reset()` restores `sticks[1]`).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test config::` and `cargo test app_state::`
Expected: FAIL.

- [ ] **Step 3: Implement `src/config.rs` and `src/app_state.rs`**

Implement clean serde schema with `#[serde(default)]` resilience, atomic temp-file + rename save, and pure state transitions with 80 ms debounce tracking.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test config::` and `cargo test app_state::`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/lib.rs src/config.rs src/app_state.rs
git commit -m "feat(config): add resilient portable config and per-stick app state machine"
```

---

### Task 6: Silent Windows Auto-Start & `--apply-silent` (`startup.rs`)

**Files:**
- Create: `src/startup.rs`
- Modify: `src/lib.rs` (export `pub mod startup;`)
- Modify: `src/main.rs` (handle `--apply-silent`)

**Interfaces:**
- Consumes: `crate::config::AppConfig`, `crate::hal::pawnio::PawnIoSmbus`, `crate::ene::controller::EneController`.
- Produces:
  - `pub fn set_auto_start(enabled: bool, exe_path: &Path) -> Result<(), String>`
  - `pub fn is_auto_start_enabled() -> bool`
  - `pub fn build_schtasks_create_args(exe_path: &Path) -> Vec<String>` (pure helper for unit tests)
  - `pub fn apply_config_with_retry<T: SmbusTransport>(bus: &mut T, cfg: &AppConfig, max_attempts: u32, delay: Duration) -> Result<usize, HalError>` (retries transient boot bus-busy errors cleanly).

- [ ] **Step 1: Write failing unit tests in `src/startup.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_schtasks_args_include_highest_rl_and_apply_silent() {
        let args = build_schtasks_create_args(Path::new(r"C:\Tools\TridentRgbLite.exe"));
        let joined = args.join(" ");
        assert!(joined.contains(r"\TridentRgbLite\AutoApply"));
        assert!(joined.contains("ONLOGON"));
        assert!(joined.contains("HIGHEST"));
        assert!(joined.contains("--apply-silent"));
    }
}
```
Also test `apply_config_with_retry` with a mock `SmbusTransport` that returns `HalError::BusBusy` twice then succeeds on the 3rd attempt.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test startup::`
Expected: FAIL.

- [ ] **Step 3: Implement `src/startup.rs` and wire `--apply-silent` in `src/main.rs`**

Ensure `schtasks.exe` runs with `CREATE_NO_WINDOW` (`0x08000000`) so toggling auto-start in the UI never flashes a console window. In `--apply-silent`, apply config and either exit immediately (`cfg.startup_exit_after_apply == true`) or jump directly into tray-only mode without creating the GUI window.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test startup::`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/lib.rs src/startup.rs src/main.rs
git commit -m "feat(startup): add silent elevated Task Scheduler auto-start and boot retry"
```

---

### Task 7: Lightweight Tray, Sleep-Wake Recovery, and Simplified Chinese GUI (`tray.rs`, `ui.rs`)

**Files:**
- Create: `src/tray.rs`
- Create: `src/ui.rs`
- Modify: `src/main.rs` (full GUI + tray + `WM_POWERBROADCAST` lifecycle)

**Interfaces:**
- Consumes: `crate::app_state::AppState`, `crate::config::AppConfig`, `crate::ene::controller::EneController`, `crate::hal::pawnio::PawnIoSmbus`, `crate::startup::{set_auto_start, is_auto_start_enabled}`.
- Produces:
  - `tray::TrayController` (Win32 tray icon + menu: `显示主界面`, `配置 1..4`, `一键关灯`, `退出`; plus `WM_POWERBROADCAST` hook calling re-apply on `PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND`).
  - `ui::run_window(...)` (on-demand `eframe`/`egui` Chinese UI that exits/destroys its render loop cleanly when user minimizes/closes to tray, keeping idle CPU ~0%).

- [ ] **Step 1: Implement `src/tray.rs` with programmatic RGBA icon, popup menu, and `WM_POWERBROADCAST` wake recovery**

Keep all tray + power broadcast logic in a clean Win32 message-only/hidden window loop (zero polling timers, wakes only on tray clicks, menu commands, or Windows power events).

- [ ] **Step 2: Implement `src/ui.rs` with complete Simplified Chinese interface**

Load Windows Chinese system font (`C:\Windows\Fonts\msyh.ttc` with fallback `simhei.ttf`) so all Chinese text renders crisply. Include:
- Top bar: `配置 1` ~ `配置 4`, global `一键关灯 (LED OFF)`, `开机自启` toggle, hardware status badge (detected sticks & `PawnIO` state).
- Stick bar: `内存条 1` / `内存条 2` selector + `同步两条内存` checkbox.
- Mode list: verified hardware modes + `手动 (逐灯珠)`.
- Center panel: clickable LED strip preview (`LED 1..N`), `同步所有灯珠` toggle, R/G/B sliders, HEX input, preset color swatches.
- Controls: `亮度`, `速度`, `方向 (默认 / 反方向)`, `应用`, `重置`, `恢复默认彩虹`, plus `关闭时最小化到托盘` & `开机应用后自动退出（0 MB 常驻，不监听睡眠唤醒）` checkboxes.
- Debounced (~80 ms) live SMBus updates when dragging sliders/picking colors.

- [ ] **Step 3: Run full test suite & release build**

Run: `cargo test` and `cargo build --release`
Expected: All unit tests PASS and `target/release/TridentRgbLite.exe` builds cleanly with zero warnings.

- [ ] **Step 4: Package `dist/` and verify portable bundle + end-to-end checks**

Run `powershell -ExecutionPolicy Bypass -File scripts/package-dist.ps1`.
Verify `dist/` contains `TridentRgbLite.exe`, `PawnIOLib.dll`, `SmbusPIIX4.bin`.
Check idle CPU/RAM in tray mode, test per-stick independent colors, global `LED OFF`, profile switching, `应用`/`重置`, and Task Scheduler `开机自启` toggle.

- [ ] **Step 5: Commit**

```bash
git add src/tray.rs src/ui.rs src/main.rs
git commit -m "feat(ui): add lightweight Chinese GUI, system tray, and wake recovery"
```

---

## Self-Review Notes (Checked Against Spec)

- **Spec Coverage:** Every V1 goal (zero G.Skill dependency, portable `dist/`, minimal resource + 0 MB exit option, verified DDR5 modes, per-stick independence + `同步两条内存`, per-LED + `同步所有灯珠`, RGB/HEX/swatches, brightness/speed/direction, global `LED OFF`, 4 profiles, Task Scheduler silent auto-start, tray + `WM_POWERBROADCAST` wake recovery, Simplified Chinese UI) maps 1:1 to Tasks 1–7.
- **Type & Name Consistency:** `SmbusTransport`, `PawnIoSmbus`, `HalError`, `EneDeviceInfo`, `EneController`, `ChannelOrder`, `AppConfig`, `ProfileConfig`, `StickConfig`, `AppState`, `set_auto_start`, `apply_config_with_retry` match identically across all tasks.
- **Review Focus Coverage:** All 5 edge/failure cases are pinned with concrete tests in Tasks 2, 3, 4, and 5.
