//! ASUS Aura USB mainboard & ARGB header lighting support (`0x0B05:0x19AF`).

pub mod controller;
pub mod protocol;

/// Errors produced when discovering or communicating with the ASUS Aura USB controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuraError {
    /// No compatible ASUS Aura USB controller was found.
    NotFound,
    /// Device exists but could not be opened (often held by BIOS Dynamic Lighting or Armoury Crate).
    AccessDeniedOrInUse(String),
    /// Controller did not respond to firmware/config query within timeout.
    Timeout,
    /// Underlying HID write/read or protocol framing failure.
    IoFailed(String),
}

impl AuraError {
    /// Returns a clear Simplified Chinese status message for the UI.
    pub fn user_message_zh(&self) -> &'static str {
        match self {
            AuraError::NotFound => "未检测到华硕主板 Aura USB 控制器",
            AuraError::AccessDeniedOrInUse(_) => {
                "主板 Aura 控制器被占用（请确认 BIOS 中已关闭 Windows 动态照明且未运行奥创）"
            }
            AuraError::Timeout => "主板 Aura 控制器响应超时",
            AuraError::IoFailed(_) => "主板 Aura USB 通信失败",
        }
    }
}

/// Abstract 65-byte HID report transport for testing ASUS Aura without live hardware.
pub trait AuraTransport {
    /// Writes a 65-byte HID output report (`report[0] == 0xEC`).
    fn write_report(&mut self, report: &[u8; 65]) -> Result<(), AuraError>;

    /// Reads a 65-byte HID input report within `timeout_ms`.
    fn read_report(&mut self, timeout_ms: i32) -> Result<[u8; 65], AuraError>;
}
