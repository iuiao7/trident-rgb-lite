//! Core library modules for TridentRGB Lite.
//!
//! Separated from `main.rs` so hardware protocol encoding, SMBus transport
//! mocking, configuration persistence, and UI state transitions can be tested
//! deterministically without a live GUI or elevated kernel handle.

pub mod ene;
pub mod hal;
pub mod probe;
