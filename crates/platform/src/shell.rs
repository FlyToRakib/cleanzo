//! Fixed Windows UI actions. There is no general "run this" entry point.

use crate::path::wide;
use crate::{ComScope, WinResult, io_err};
use std::path::Path;
use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;
use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW, SW_SHOWNORMAL};
use windows::core::{PCWSTR, w};

#[derive(Debug, Clone, Copy)]
pub enum Tool {
    StorageSense,
    OptimizeDrives,
    InstalledApps,
    RecycleBin,
}

pub fn open_tool(tool: Tool) -> WinResult<()> {
    let target = match tool {
        Tool::StorageSense => w!("ms-settings:storagesense"),
        Tool::OptimizeDrives => w!("dfrgui.exe"),
        Tool::InstalledApps => w!("ms-settings:appsfeatures"),
        Tool::RecycleBin => w!("shell:RecycleBinFolder"),
    };
    let _com = ComScope::new(COINIT_APARTMENTTHREADED);
    // SAFETY: all strings are static literals.
    let r = unsafe { ShellExecuteW(None, w!("open"), target, None, None, SW_SHOWNORMAL) };
    if r.0 as usize > 32 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// A plain Windows message, for when the app itself cannot open.
pub fn alert(text: &str) {
    let t = wide(text);
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe { MessageBoxW(None, PCWSTR(t.as_ptr()), w!("Cleanzo"), MB_OK | MB_ICONERROR) };
}

/// Show an item in Explorer without opening it.
pub fn reveal(path: &Path) -> WinResult<()> {
    let _com = ComScope::new(COINIT_APARTMENTTHREADED);
    let p = wide(path);
    // SAFETY: the ID list is freed exactly once after use.
    unsafe {
        let id = ILCreateFromPathW(PCWSTR(p.as_ptr()));
        if id.is_null() {
            return Err(std::io::Error::from(std::io::ErrorKind::NotFound));
        }
        let r = SHOpenFolderAndSelectItems(id, None, 0).map_err(io_err);
        ILFree(Some(id));
        r
    }
}
