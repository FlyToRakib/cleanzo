//! Read-only evidence about running programs and installers. Nothing is ever terminated.

use std::collections::HashSet;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;
use windows::core::w;

pub struct Running {
    /// Lowercase executable names.
    pub names: HashSet<String>,
    /// Full image paths where Windows let us read them.
    pub paths: Vec<PathBuf>,
}

/// `None` when the process list is unavailable. Callers must treat that as "might be running".
pub fn running(with_paths: bool) -> Option<Running> {
    let mut out = Running { names: HashSet::new(), paths: vec![] };
    // SAFETY: the snapshot is owned and the entry has its size field set as required.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let _own = OwnedHandle::from_raw_handle(snap.0);
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        Process32FirstW(snap, &mut e).ok()?;
        loop {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            out.names.insert(String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase());
            if with_paths && let Some(p) = image_path(e.th32ProcessID) {
                out.paths.push(p);
            }
            if Process32NextW(snap, &mut e).is_err() {
                return Some(out);
            }
        }
    }
}

fn image_path(pid: u32) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: the handle is owned and the buffer length is passed in and out.
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let _own = OwnedHandle::from_raw_handle(p.0);
        QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).ok()?;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]).into())
}

/// True while Windows Installer is running a transaction.
pub fn installer_active() -> bool {
    // SAFETY: opening a named mutex for synchronisation only.
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!("Global\\_MSIExecute")) } {
        Ok(m) => {
            // SAFETY: we own this handle.
            drop(unsafe { OwnedHandle::from_raw_handle(m.0) });
            true
        }
        // Any answer other than "does not exist" means it may be active.
        Err(e) => e.code() != windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult(),
    }
}
