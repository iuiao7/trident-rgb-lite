//! Core library modules for TridentRGB Lite.
//!
//! Separated from `main.rs` so hardware protocol encoding, SMBus transport
//! mocking, configuration persistence, and UI state transitions can be tested
//! deterministically without a live GUI or elevated kernel handle.

pub mod app_state;
pub mod aura_usb;
pub mod config;
pub mod ene;
pub mod hal;
pub mod probe;
pub mod startup;
pub mod tray;
pub mod ui;
