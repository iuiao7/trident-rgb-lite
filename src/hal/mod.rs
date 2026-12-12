//! Hardware Abstraction Layer (HAL) for SMBus access.

pub mod pawnio;

/// Errors produced while initializing PawnIO or executing SMBus transactions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HalError {
    /// `PawnIOLib.dll` could not be found in app directory or `C:\Program Files\PawnIO`.
    DllNotFound,
    /// `SmbusPIIX4.bin` module file is missing or unreadable.
    ModuleMissing,
    /// Process lacks Administrator privileges required by `PawnIO`.
    AdminRequired,
    /// `PawnIO` kernel service is not installed or not running.
    ServiceUnavailable,
    /// Another hardware tool holds the SMBus mutex or controller is busy.
    BusBusy,
    /// Target SMBus slave address did not ACK.
    NoResponse,
    /// Underlying driver or OS error with diagnostic detail.
    IoFailed(String),
}

impl HalError {
    /// Returns a clear Simplified Chinese error message suitable for end users.
    pub fn user_message_zh(&self) -> &'static str {
        match self {
            HalError::DllNotFound => {
                "找不到 PawnIOLib.dll，请确认程序目录或 C:\\Program Files\\PawnIO\\ 下存在该文件。"
            }
            HalError::ModuleMissing => {
                "找不到官方签名模块 SmbusPIIX4.bin，请确认它与主程序放在同一目录。"
            }
            HalError::AdminRequired => {
                "访问内存条灯光需要管理员权限，请右键以管理员身份运行本程序。"
            }
            HalError::ServiceUnavailable => {
                "未检测到运行中的 PawnIO 驱动服务，请先确认系统已安装并启用 PawnIO。"
            }
            HalError::BusBusy => {
                "SMBus 总线正被其他硬件监控软件占用，请稍后重试。"
            }
            HalError::NoResponse => {
                "目标内存地址无响应。"
            }
            HalError::IoFailed(_) => {
                "底层硬件通信失败，请检查主板 SMBus 状态或查看日志。"
            }
        }
    }
}

/// Abstract SMBus transport so ENE DRAM protocol code can be tested with a mock bus.
pub trait SmbusTransport {
    /// Sends an SMBus quick write (used to probe whether a slave address ACKs).
    fn quick_write(&mut self, port: u8, addr: u8) -> Result<(), HalError>;

    /// Reads a single byte (`I2C_SMBUS_BYTE`, protocol 1).
    fn read_byte(&mut self, port: u8, addr: u8) -> Result<u8, HalError>;

    /// Reads a byte from `cmd` register (`I2C_SMBUS_BYTE_DATA`, protocol 2).
    fn read_byte_data(&mut self, port: u8, addr: u8, cmd: u8) -> Result<u8, HalError>;

    /// Writes a byte to `cmd` register (`I2C_SMBUS_BYTE_DATA`, protocol 2).
    fn write_byte_data(&mut self, port: u8, addr: u8, cmd: u8, val: u8) -> Result<(), HalError>;

    /// Writes a 16-bit word to `cmd` register (`I2C_SMBUS_WORD_DATA`, protocol 3).
    fn write_word_data(&mut self, port: u8, addr: u8, cmd: u8, val: u16) -> Result<(), HalError>;

    /// Writes up to 32 bytes using SMBus block write (`I2C_SMBUS_BLOCK_DATA`, protocol 5).
    fn write_block_data(&mut self, port: u8, addr: u8, cmd: u8, data: &[u8]) -> Result<(), HalError>;

    /// Executes a multi-transaction sequence while holding the bus mutex and selected port
    /// so external tools cannot interleave between 16-bit ENE address setup and data transfer.
    fn with_port_lock(
        &mut self,
        _port: u8,
        op: &mut dyn FnMut(&mut dyn SmbusTransport) -> Result<(), HalError>,
    ) -> Result<(), HalError>
    where
        Self: Sized,
    {
        op(self)
    }
}
