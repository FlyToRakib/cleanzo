//! The only crate that talks to Win32, COM and WinRT.
//!
//! `fs` holds the handle-bound primitives. Path-only deletion does not exist here on purpose.

pub mod chain;
pub mod dir;
pub mod folders;
pub mod fs;
pub mod health;
pub mod packages;
pub mod path;
pub mod process;
pub mod recycle;
pub mod registry;
pub mod shell;
pub mod tree;
pub mod volumes;

pub type WinResult<T> = std::io::Result<T>;

pub(crate) fn io_err(e: windows::core::Error) -> std::io::Error {
    // HRESULT_FROM_WIN32 codes unwrap to the original Win32 error.
    let code = e.code().0 as u32;
    if code & 0xFFFF_0000 == 0x8007_0000 {
        std::io::Error::from_raw_os_error((code & 0xFFFF) as i32)
    } else {
        std::io::Error::other(e.to_string())
    }
}

/// Initialises COM for the current scope and balances it on drop.
pub(crate) struct ComScope(bool);

impl ComScope {
    pub fn new(model: windows::Win32::System::Com::COINIT) -> Self {
        // SAFETY: plain COM initialisation; balanced by Drop only when it succeeded.
        Self(unsafe { windows::Win32::System::Com::CoInitializeEx(None, model) }.is_ok())
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx above on this same thread.
            unsafe { windows::Win32::System::Com::CoUninitialize() }
        }
    }
}
