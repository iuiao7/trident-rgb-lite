//! PawnIO + `SmbusPIIX4.bin` implementation of [`crate::hal::SmbusTransport`].
//!
//! Uses dynamic loading for `PawnIOLib.dll` so missing-DLL conditions yield a
//! structured [`HalError`] rather than an OS loader popup, and coordinates all
//! SMBus access under the `Global\Access_SMBUS.HTP.Method` named mutex.

use std::ffi::{c_char, CString};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use libloading::{Library, Symbol};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

use crate::hal::{HalError, SmbusTransport};

pub const I2C_SMBUS_WRITE: u64 = 0;
pub const I2C_SMBUS_READ: u64 = 1;

pub const I2C_SMBUS_QUICK: u64 = 0;
pub const I2C_SMBUS_BYTE: u64 = 1;
pub const I2C_SMBUS_BYTE_DATA: u64 = 2;
pub const I2C_SMBUS_WORD_DATA: u64 = 3;
pub const I2C_SMBUS_BLOCK_DATA: u64 = 5;

const I2C_SMBUS_BLOCK_MAX: usize = 32;
const SMBUS_MUTEX_TIMEOUT_MS: u32 = 1000;

/// Identity returned by `SmbusPIIX4` `ioctl_identity`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piix4Identity {
    pub controller_tag: u64,
    pub io_base: u64,
    pub pci_ids: u64,
}

/// Builds the 5-element `ULONG64` input array for `ioctl_smbus_xfer` simple protocols
/// (`QUICK`, `BYTE`, `BYTE_DATA`, `WORD_DATA`).
pub fn build_xfer_simple_in(
    addr: u8,
    read_write: u64,
    command: u8,
    protocol: u64,
    data: u16,
) -> [u64; 5] {
    [
        addr as u64,
        read_write,
        command as u64,
        protocol,
        data as u64,
    ]
}

/// Builds the 9-element `ULONG64` input array for `ioctl_smbus_xfer` block writes.
///
/// Matches `SmbusPIIX4.p`'s `unpack_bytes_le(in, in_data, 33, 4 * 8, 0)`, where
/// byte 0 is the payload length (`1..=32`) followed by payload bytes packed
/// little-endian across `in[4..9]`.
pub fn build_xfer_block_in(addr: u8, command: u8, data: &[u8]) -> Result<[u64; 9], HalError> {
    if data.is_empty() || data.len() > I2C_SMBUS_BLOCK_MAX {
        return Err(HalError::IoFailed(format!(
            "SMBus block write length {} out of range 1..={I2C_SMBUS_BLOCK_MAX}",
            data.len()
        )));
    }

    let mut out = [0u64; 9];
    out[0] = addr as u64;
    out[1] = I2C_SMBUS_WRITE;
    out[2] = command as u64;
    out[3] = I2C_SMBUS_BLOCK_DATA;

    let mut raw = [0u8; 40];
    raw[0] = data.len() as u8;
    raw[1..=data.len()].copy_from_slice(data);

    for (idx, chunk) in raw.chunks_exact(8).enumerate() {
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(chunk);
        out[4 + idx] = u64::from_le_bytes(bytes);
    }

    Ok(out)
}

/// Returns `true` when `WaitForSingleObject` granted ownership of the SMBus mutex,
/// including `WAIT_ABANDONED` (a prior holder exited without releasing it).
pub fn is_mutex_acquired(wait_code: u32) -> bool {
    wait_code == WAIT_OBJECT_0.0 || wait_code == WAIT_ABANDONED.0
}

type FnPawnIoOpen = unsafe extern "system" fn(*mut HANDLE) -> i32;
type FnPawnIoLoad = unsafe extern "system" fn(HANDLE, *const u8, usize) -> i32;
type FnPawnIoExecute =
    unsafe extern "system" fn(HANDLE, *const c_char, *const u64, usize, *mut u64, usize, *mut usize) -> i32;
type FnPawnIoClose = unsafe extern "system" fn(HANDLE) -> i32;

struct PawnIoApi {
    _lib: Arc<Library>,
    open: FnPawnIoOpen,
    load: FnPawnIoLoad,
    execute: FnPawnIoExecute,
    close: FnPawnIoClose,
}

impl PawnIoApi {
    fn load_library() -> Result<Self, HalError> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("PawnIOLib.dll"));
                // Also support direct cargo run/release invocations from target/{debug,release}/.
                if let Some(repo_root) = dir.parent().and_then(|p| p.parent()) {
                    candidates.push(repo_root.join("dist").join("PawnIOLib.dll"));
                    candidates.push(repo_root.join("vendor").join("PawnIO").join("PawnIOLib.dll"));
                }
            }
        }
        candidates.push(PathBuf::from("dist").join("PawnIOLib.dll"));
        candidates.push(PathBuf::from(r"C:\Program Files\PawnIO\PawnIOLib.dll"));

        let mut last_err = None;
        for path in &candidates {
            if !path.is_file() {
                continue;
            }
            match unsafe { Library::new(path) } {
                Ok(lib) => {
                    let lib = Arc::new(lib);
                    unsafe {
                        let open: Symbol<FnPawnIoOpen> = lib
                            .get(b"pawnio_open\0")
                            .map_err(|e| HalError::IoFailed(e.to_string()))?;
                        let load: Symbol<FnPawnIoLoad> = lib
                            .get(b"pawnio_load\0")
                            .map_err(|e| HalError::IoFailed(e.to_string()))?;
                        let execute: Symbol<FnPawnIoExecute> = lib
                            .get(b"pawnio_execute\0")
                            .map_err(|e| HalError::IoFailed(e.to_string()))?;
                        let close: Symbol<FnPawnIoClose> = lib
                            .get(b"pawnio_close\0")
                            .map_err(|e| HalError::IoFailed(e.to_string()))?;
                        return Ok(Self {
                            open: *open,
                            load: *load,
                            execute: *execute,
                            close: *close,
                            _lib: lib,
                        });
                    }
                }
                Err(err) => {
                    last_err = Some(err.to_string());
                }
            }
        }

        if let Some(detail) = last_err {
            Err(HalError::IoFailed(format!(
                "failed loading PawnIOLib.dll: {detail}"
            )))
        } else {
            Err(HalError::DllNotFound)
        }
    }
}

/// RAII lock around `Global\Access_SMBUS.HTP.Method`.
struct NamedMutexGuard {
    handle: HANDLE,
}

impl NamedMutexGuard {
    fn acquire() -> Result<Self, HalError> {
        let name: Vec<u16> = "Global\\Access_SMBUS.HTP.Method\0".encode_utf16().collect();
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.map_err(|e| {
            if e.code().0 == 0x80070005u32 as i32 {
                HalError::AdminRequired
            } else {
                HalError::IoFailed(format!("CreateMutexW failed: {e}"))
            }
        })?;

        let wait_result = unsafe { WaitForSingleObject(handle, SMBUS_MUTEX_TIMEOUT_MS) };
        if !is_mutex_acquired(wait_result.0) {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(HalError::BusBusy);
        }

        Ok(Self { handle })
    }
}

impl Drop for NamedMutexGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.handle);
            let _ = CloseHandle(self.handle);
        }
    }
}

/// Maps `HRESULT` / `NTSTATUS` returned by `PawnIOLib` into typed [`HalError`] values.
fn map_hresult(hr: i32, context: &str) -> HalError {
    let code = hr as u32;
    match code {
        0x8007_0005 | 0xC000_0022 | 0xD000_0022 => HalError::AdminRequired,
        0x8007_0002 | 0x8007_0003 | 0xC000_0034 | 0xD000_0034 => HalError::ServiceUnavailable,
        0x8007_00AA | 0x8007_0079 | 0x8000_0011 | 0x9000_0011 | 0xC000_00B5 | 0xD000_00B5 => {
            HalError::BusBusy
        }
        0x8007_0037 | 0x8007_01B1 | 0x8007_0490 | 0xC000_000E | 0xD000_000E => {
            HalError::NoResponse
        }
        _ => HalError::IoFailed(format!("{context}: HRESULT 0x{code:08X}")),
    }
}

/// Live PawnIO SMBus controller session loaded with `SmbusPIIX4.bin`.
pub struct PawnIoSmbus {
    api: PawnIoApi,
    handle: HANDLE,
    locked_port: Option<u8>,
}

impl fmt::Debug for PawnIoSmbus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PawnIoSmbus")
            .field("handle", &self.handle)
            .finish()
    }
}

impl Drop for PawnIoSmbus {
    fn drop(&mut self) {
        if self.handle != INVALID_HANDLE_VALUE && !self.handle.is_invalid() {
            unsafe {
                let _ = (self.api.close)(self.handle);
            }
        }
    }
}

impl PawnIoSmbus {
    /// Opens `PawnIO`, loads the signed `SmbusPIIX4.bin` module, and validates PIIX4 init.
    pub fn open(module_path: &Path) -> Result<Self, HalError> {
        let blob = fs::read(module_path).map_err(|_| HalError::ModuleMissing)?;
        if blob.is_empty() {
            return Err(HalError::ModuleMissing);
        }

        let api = PawnIoApi::load_library()?;
        let mut handle = INVALID_HANDLE_VALUE;
        let hr = unsafe { (api.open)(&mut handle) };
        if hr < 0 {
            return Err(map_hresult(hr, "pawnio_open"));
        }

        let session = Self {
            api,
            handle,
            locked_port: None,
        };
        let hr_load = unsafe { (session.api.load)(session.handle, blob.as_ptr(), blob.len()) };
        if hr_load < 0 {
            return Err(map_hresult(hr_load, "pawnio_load"));
        }

        Ok(session)
    }

    /// Executes a named PawnIO module function with raw `u64` buffers.
    fn execute(&self, fn_name: &str, input: &[u64], out_len: usize) -> Result<Vec<u64>, HalError> {
        let c_name = CString::new(fn_name).map_err(|e| HalError::IoFailed(e.to_string()))?;
        let mut out = vec![0u64; out_len];
        let mut returned: usize = 0;

        let hr = unsafe {
            (self.api.execute)(
                self.handle,
                c_name.as_ptr(),
                if input.is_empty() {
                    std::ptr::null()
                } else {
                    input.as_ptr()
                },
                input.len(),
                if out.is_empty() {
                    std::ptr::null_mut()
                } else {
                    out.as_mut_ptr()
                },
                out.len(),
                &mut returned,
            )
        };

        if hr < 0 {
            return Err(map_hresult(hr, fn_name));
        }

        out.truncate(returned.min(out.len()));
        Ok(out)
    }

    /// Queries the PIIX4 controller identity (`ioctl_identity`).
    pub fn identity(&mut self) -> Result<Piix4Identity, HalError> {
        let out = self.execute("ioctl_identity", &[], 3)?;
        if out.len() < 3 {
            return Err(HalError::IoFailed(
                "ioctl_identity returned fewer than 3 fields".into(),
            ));
        }
        Ok(Piix4Identity {
            controller_tag: out[0],
            io_base: out[1],
            pci_ids: out[2],
        })
    }

    /// Queries the currently selected PIIX4 SMBus port (`-1` = read without changing).
    pub fn current_port(&self) -> Result<u64, HalError> {
        let _mutex = NamedMutexGuard::acquire()?;
        let out = self.execute("ioctl_piix4_port_sel", &[(-1i64) as u64], 1)?;
        Ok(out.first().copied().unwrap_or(0))
    }

    /// Forces PIIX4 port selection back to `port` (useful if a prior crashed run left it on port 3/4).
    pub fn select_port(&self, port: u8) -> Result<u64, HalError> {
        let _mutex = NamedMutexGuard::acquire()?;
        let out = self.execute("ioctl_piix4_port_sel", &[port as u64], 1)?;
        Ok(out.first().copied().unwrap_or(0))
    }

    /// Returns low-level mutex and `ioctl_piix4_port_sel(-1)` raw HRESULT diagnostics.
    pub fn diagnose_bus(&self) -> String {
        let name: Vec<u16> = "Global\\Access_SMBUS.HTP.Method\0".encode_utf16().collect();
        let handle = match unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) } {
            Ok(h) => h,
            Err(e) => return format!("CreateMutexW failed: {e}"),
        };
        let wait = unsafe { WaitForSingleObject(handle, 1000) };
        if !is_mutex_acquired(wait.0) {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return format!(
                "Mutex WaitForSingleObject returned 0x{:08X} (0x102 = WAIT_TIMEOUT, held by another process)",
                wait.0
            );
        }

        let mut out = [0u64; 1];
        let mut returned = 0usize;
        let c_name = CString::new("ioctl_piix4_port_sel").unwrap();
        let input = [(-1i64) as u64];
        let hr = unsafe {
            (self.api.execute)(
                self.handle,
                c_name.as_ptr(),
                input.as_ptr(),
                1,
                out.as_mut_ptr(),
                1,
                &mut returned,
            )
        };
        unsafe {
            let _ = ReleaseMutex(handle);
            let _ = CloseHandle(handle);
        }
        format!(
            "Mutex acquired (wait=0x{:X}), ioctl_piix4_port_sel(-1) hr=0x{:08X}, out={:?}",
            wait.0, hr as u32, &out[..returned.min(1)]
        )
    }

    /// Acquires the SMBus mutex, selects `port`, runs `op`, and restores the previous port.
    fn with_port<R, F>(&self, port: u8, op: F) -> Result<R, HalError>
    where
        F: FnOnce(&Self) -> Result<R, HalError>,
    {
        if self.locked_port == Some(port) {
            return op(self);
        }

        let _mutex = NamedMutexGuard::acquire()?;
        let prev_out = self.execute("ioctl_piix4_port_sel", &[port as u64], 1)?;
        let prev_port = prev_out.first().copied();

        let result = op(self);

        // Always restore the original port if we switched away from it so other
        // motherboard utilities expecting port 0 are never left stranded.
        if let Some(prev) = prev_port {
            if prev != port as u64 {
                let _ = self.execute("ioctl_piix4_port_sel", &[prev], 1);
            }
        }

        result
    }
}

impl SmbusTransport for PawnIoSmbus {
    fn quick_write(&mut self, port: u8, addr: u8) -> Result<(), HalError> {
        let input = build_xfer_simple_in(addr, I2C_SMBUS_WRITE, 0, I2C_SMBUS_QUICK, 0);
        self.with_port(port, |s| s.execute("ioctl_smbus_xfer", &input[..4], 0).map(|_| ()))
    }

    fn read_byte(&mut self, port: u8, addr: u8) -> Result<u8, HalError> {
        let input = build_xfer_simple_in(addr, I2C_SMBUS_READ, 0, I2C_SMBUS_BYTE, 0);
        self.with_port(port, |s| {
            let out = s.execute("ioctl_smbus_xfer", &input[..4], 1)?;
            Ok((out.first().copied().unwrap_or(0) & 0xFF) as u8)
        })
    }

    fn read_byte_data(&mut self, port: u8, addr: u8, cmd: u8) -> Result<u8, HalError> {
        let input = build_xfer_simple_in(addr, I2C_SMBUS_READ, cmd, I2C_SMBUS_BYTE_DATA, 0);
        self.with_port(port, |s| {
            let out = s.execute("ioctl_smbus_xfer", &input[..4], 1)?;
            Ok((out.first().copied().unwrap_or(0) & 0xFF) as u8)
        })
    }

    fn write_byte_data(&mut self, port: u8, addr: u8, cmd: u8, val: u8) -> Result<(), HalError> {
        let input = build_xfer_simple_in(addr, I2C_SMBUS_WRITE, cmd, I2C_SMBUS_BYTE_DATA, val as u16);
        self.with_port(port, |s| s.execute("ioctl_smbus_xfer", &input, 0).map(|_| ()))
    }

    fn write_word_data(&mut self, port: u8, addr: u8, cmd: u8, val: u16) -> Result<(), HalError> {
        let input = build_xfer_simple_in(addr, I2C_SMBUS_WRITE, cmd, I2C_SMBUS_WORD_DATA, val);
        self.with_port(port, |s| s.execute("ioctl_smbus_xfer", &input, 0).map(|_| ()))
    }

    fn write_block_data(&mut self, port: u8, addr: u8, cmd: u8, data: &[u8]) -> Result<(), HalError> {
        let input = build_xfer_block_in(addr, cmd, data)?;
        self.with_port(port, |s| s.execute("ioctl_smbus_xfer", &input, 0).map(|_| ()))
    }

    fn with_port_lock(
        &mut self,
        port: u8,
        op: &mut dyn FnMut(&mut dyn SmbusTransport) -> Result<(), HalError>,
    ) -> Result<(), HalError> {
        if self.locked_port == Some(port) {
            return op(self);
        }
        let _mutex = NamedMutexGuard::acquire()?;
        let prev_out = self.execute("ioctl_piix4_port_sel", &[port as u64], 1)?;
        let prev_port = prev_out.first().copied();

        self.locked_port = Some(port);
        let result = op(self);
        self.locked_port = None;

        if let Some(prev) = prev_port {
            if prev != port as u64 {
                let _ = self.execute("ioctl_piix4_port_sel", &[prev], 1);
            }
        }
        result
    }
}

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
        assert_eq!(&buf[0..4], &[0x70, 0, 0x03, 5]);
        assert_eq!(buf[4] & 0xFF, 3);
        assert_eq!((buf[4] >> 8) & 0xFF, 0x11);
        assert_eq!((buf[4] >> 16) & 0xFF, 0x22);
        assert_eq!((buf[4] >> 24) & 0xFF, 0x33);
    }

    #[test]
    fn test_missing_module_returns_module_missing_error() {
        let err = PawnIoSmbus::open(Path::new("nonexistent_SmbusPIIX4.bin")).unwrap_err();
        assert!(matches!(
            err,
            HalError::ModuleMissing | HalError::DllNotFound | HalError::AdminRequired
        ));
        assert!(!err.user_message_zh().is_empty());
    }

    #[test]
    fn test_mutex_wait_status_accepts_abandoned_and_rejects_timeout() {
        assert!(is_mutex_acquired(0x0000_0000));
        assert!(is_mutex_acquired(0x0000_0080));
        assert!(!is_mutex_acquired(0x0000_0102));
    }
}
