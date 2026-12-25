//! Known folders, resolved through Windows and then to their real location.

use crate::{WinResult, fs, io_err};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::*;
use windows::core::GUID;

fn known(id: &GUID) -> WinResult<PathBuf> {
    // SAFETY: the returned string is copied, then freed exactly once as documented.
    let raw = unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(io_err)?;
        let s = OsString::from_wide(p.as_wide());
        CoTaskMemFree(Some(p.0.cast()));
        PathBuf::from(s)
    };
    Ok(fs::canonical_dir(&raw).unwrap_or(raw))
}

/// Folder locations the policy and rules are built on. Injected everywhere so tests can point the
/// whole application at a sandbox.
#[derive(Debug, Clone)]
pub struct Folders {
    pub profile: PathBuf,
    pub local: PathBuf,
    pub local_low: PathBuf,
    pub roaming: PathBuf,
    /// Desktop, Documents and similar. Never cleaned automatically.
    pub personal: Vec<PathBuf>,
    /// Windows, Program Files, ProgramData and the parent of all profiles.
    pub system: Vec<PathBuf>,
    pub profiles_root: PathBuf,
    pub start_menus: Vec<PathBuf>,
}

impl Folders {
    pub fn current() -> WinResult<Self> {
        let many = |ids: &[&GUID]| ids.iter().filter_map(|i| known(i).ok()).collect::<Vec<_>>();
        let mut personal = many(&[
            &FOLDERID_Desktop,
            &FOLDERID_Documents,
            &FOLDERID_Downloads,
            &FOLDERID_Pictures,
            &FOLDERID_Videos,
            &FOLDERID_Music,
            &FOLDERID_SavedGames,
            &FOLDERID_Favorites,
            &FOLDERID_Contacts,
            &FOLDERID_Links,
        ]);
        personal.extend(["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(std::env::var_os).map(PathBuf::from));
        Ok(Self {
            profile: known(&FOLDERID_Profile)?,
            local: known(&FOLDERID_LocalAppData)?,
            local_low: known(&FOLDERID_LocalAppDataLow)?,
            roaming: known(&FOLDERID_RoamingAppData)?,
            personal,
            // Windows is required: without it the policy could not protect the system.
            system: std::iter::once(known(&FOLDERID_Windows)?)
                .chain(many(&[&FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX64, &FOLDERID_ProgramFilesX86, &FOLDERID_ProgramData]))
                .collect(),
            profiles_root: known(&FOLDERID_UserProfiles)?,
            start_menus: many(&[&FOLDERID_Programs, &FOLDERID_CommonPrograms]),
        })
    }
}
