use crate::path::wide;
use crate::{WinResult, io_err};
use std::path::Path;
use windows::Win32::Storage::FileSystem::*;
use windows::core::PCWSTR;

#[derive(Debug, Clone)]
pub struct Volume {
    pub id: String,
    pub mount: String,
    pub label: String,
    pub file_system: String,
    pub total: u64,
    pub free: u64,
}

const DRIVE_FIXED: u32 = 3;

fn text(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())])
}

/// Local fixed volumes only. Network, removable and optical drives are left out.
pub fn fixed() -> Vec<Volume> {
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).filter_map(|i| describe(&format!("{}:\\", (b'A' + i) as char))).collect()
}

fn describe(mount: &str) -> Option<Volume> {
    let m = wide(mount);
    let root = PCWSTR(m.as_ptr());
    let (mut label, mut fs, mut guid) = ([0u16; 261], [0u16; 261], [0u16; 64]);
    // SAFETY: `m` outlives the calls and all buffers are passed with their real length.
    unsafe {
        if GetDriveTypeW(root) != DRIVE_FIXED {
            return None;
        }
        GetVolumeInformationW(root, Some(&mut label), None, None, None, Some(&mut fs)).ok()?;
        GetVolumeNameForVolumeMountPointW(root, &mut guid).ok()?;
    }
    let (total, free) = space(Path::new(mount)).ok()?;
    Some(Volume { id: text(&guid), mount: mount.into(), label: text(&label), file_system: text(&fs), total, free })
}

/// (total, free) bytes of the volume holding `path`.
pub fn space(path: &Path) -> WinResult<(u64, u64)> {
    let p = wide(path);
    let (mut total, mut free) = (0u64, 0u64);
    // SAFETY: out pointers are valid for the call.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(p.as_ptr()), None, Some(&mut total), Some(&mut free)) }.map_err(io_err)?;
    Ok((total, free))
}
