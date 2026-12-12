//! Pure UI & tray state machine with draft/saved tracking and debounced live preview.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::config::{AppConfig, ProfileConfig, StickConfig, PROFILE_COUNT};
use crate::ene::controller::StickApplyCommand;
use crate::ene::registers::EneMode;

pub const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(80);

/// Holds saved vs draft configuration state for the UI and tray menu.
#[derive(Debug, Clone)]
pub struct AppState {
    pub saved: AppConfig,
    pub draft: AppConfig,
    pub selected_stick: usize,
    pub dirty: bool,
    pub debounce_deadline: Option<Instant>,
}

impl AppState {
    /// Creates an [`AppState`] from a loaded [`AppConfig`].
    pub fn new(mut saved: AppConfig) -> Self {
        saved.normalize(2);
        Self {
            draft: saved.clone(),
            saved,
            selected_stick: 0,
            dirty: false,
            debounce_deadline: None,
        }
    }

    /// Returns the active profile inside `draft`.
    pub fn active_profile(&self) -> &ProfileConfig {
        let idx = self.draft.active_profile.min(PROFILE_COUNT - 1);
        &self.draft.profiles[idx]
    }

    /// Returns a mutable reference to the active profile inside `draft`.
    pub fn active_profile_mut(&mut self) -> &mut ProfileConfig {
        let idx = self.draft.active_profile.min(PROFILE_COUNT - 1);
        &mut self.draft.profiles[idx]
    }

    /// Switches to preset `idx` (`0..4`) and clears global `led_off` so the profile lights up.
    pub fn select_profile(&mut self, idx: usize) {
        let clamped = idx.min(PROFILE_COUNT - 1);
        self.draft.active_profile = clamped;
        self.draft.led_off = false;
        self.dirty = self.draft != self.saved;
    }

    /// Toggles the global `led_off` flag without modifying any profile colors/effects.
    pub fn toggle_led_off(&mut self) {
        self.draft.led_off = !self.draft.led_off;
        self.dirty = self.draft != self.saved;
    }

    /// Updates `sync_sticks` for the active profile while keeping stick 1's data intact until saved.
    pub fn set_sync_sticks(&mut self, sync: bool) {
        self.active_profile_mut().sync_sticks = sync;
        if sync {
            self.selected_stick = 0;
        }
        self.dirty = true;
    }

    /// Persists `draft` to `config.json` and clears dirty status.
    pub fn apply(&mut self, path: &Path) -> std::io::Result<()> {
        self.draft.save_atomic(path)?;
        self.saved = self.draft.clone();
        self.dirty = false;
        self.debounce_deadline = None;
        Ok(())
    }

    /// Discards unsaved UI changes and restores `draft` from `saved`.
    pub fn reset(&mut self) {
        self.draft = self.saved.clone();
        self.dirty = false;
        self.debounce_deadline = None;
    }

    /// Resets the currently selected stick (or all sticks if synced) to factory-like Rainbow.
    pub fn restore_default_rainbow(&mut self) {
        self.draft.led_off = false;
        let stick = self.active_stick_mut();
        *stick = StickConfig::default();
        self.dirty = true;
    }

    /// Returns the effective [`StickConfig`] for `stick_idx` (uses `sticks[0]` when `sync_sticks`).
    pub fn effective_stick_config(&self, stick_idx: usize) -> &StickConfig {
        let profile = self.active_profile();
        if profile.sync_sticks {
            &profile.sticks[0]
        } else {
            profile
                .sticks
                .get(stick_idx)
                .unwrap_or(&profile.sticks[0])
        }
    }

    /// Returns a mutable reference to the currently edited stick (`0` when `sync_sticks`).
    pub fn active_stick_mut(&mut self) -> &mut StickConfig {
        let idx = if self.active_profile().sync_sticks {
            0
        } else {
            self.selected_stick
        };
        let profile = self.active_profile_mut();
        if idx >= profile.sticks.len() {
            profile.sticks.resize_with(idx + 1, StickConfig::default);
        }
        &mut profile.sticks[idx]
    }

    /// Marks `draft` dirty and schedules a debounced hardware preview `80ms` from `now`.
    pub fn mark_edited(&mut self, now: Instant) {
        self.dirty = true;
        self.debounce_deadline = Some(now + PREVIEW_DEBOUNCE);
    }

    /// Consumes the pending preview trigger once `now` reaches `debounce_deadline`.
    pub fn take_due_preview(&mut self, now: Instant) -> bool {
        if let Some(deadline) = self.debounce_deadline {
            if now >= deadline {
                self.debounce_deadline = None;
                return true;
            }
        }
        false
    }

    /// Converts the effective config for `stick_idx` into a hardware [`StickApplyCommand`].
    pub fn build_apply_command(&self, stick_idx: usize) -> StickApplyCommand {
        if self.draft.led_off {
            return StickApplyCommand {
                mode: EneMode::Off,
                colors: Vec::new(),
                brightness: 0,
                speed: 2,
                direction: crate::ene::registers::EneDirection::Forward,
            };
        }
        let s = self.effective_stick_config(stick_idx);
        StickApplyCommand {
            mode: s.mode,
            colors: s.colors.clone(),
            brightness: s.brightness,
            speed: s.speed,
            direction: s.direction,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ene::registers::EneMode;

    #[test]
    fn test_select_profile_clears_led_off_without_mutating_other_profiles() {
        let mut cfg = AppConfig::default();
        cfg.led_off = true;
        cfg.profiles[0].sticks[0].colors[0] = [255, 10, 20];
        let mut state = AppState::new(cfg);

        state.select_profile(1);
        assert!(!state.draft.led_off);
        assert_eq!(state.draft.active_profile, 1);
        assert_eq!(state.draft.profiles[0].sticks[0].colors[0], [255, 10, 20]);
    }

    #[test]
    fn test_sync_sticks_uses_stick0_without_erasing_stick1_before_apply() {
        let mut cfg = AppConfig::default();
        cfg.profiles[0].sync_sticks = false;
        cfg.profiles[0].sticks[0].mode = EneMode::Static;
        cfg.profiles[0].sticks[1].mode = EneMode::Breathing;
        let mut state = AppState::new(cfg);

        state.set_sync_sticks(true);
        assert_eq!(state.effective_stick_config(1).mode, EneMode::Static);
        assert!(state.dirty);

        state.reset();
        assert!(!state.draft.profiles[0].sync_sticks);
        assert_eq!(state.effective_stick_config(1).mode, EneMode::Breathing);
    }

    #[test]
    fn test_debounce_preview_fires_after_80ms() {
        let mut state = AppState::new(AppConfig::default());
        let t0 = Instant::now();
        state.mark_edited(t0);
        assert!(!state.take_due_preview(t0 + Duration::from_millis(40)));
        assert!(state.take_due_preview(t0 + Duration::from_millis(80)));
        assert!(!state.take_due_preview(t0 + Duration::from_millis(120)));
    }
}
