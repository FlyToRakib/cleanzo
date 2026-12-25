//! Store and MSIX packages registered for the current user.

use windows::Management::Deployment::PackageManager;
use windows::core::HSTRING;

/// (name, publisher) pairs, or `None` when the inventory is unavailable.
pub fn current_user() -> Option<Vec<(String, String)>> {
    let _com = crate::ComScope::new(windows::Win32::System::Com::COINIT_MULTITHREADED);
    let list = PackageManager::new().ok()?.FindPackagesByUserSecurityId(&HSTRING::new()).ok()?;
    let mut out = vec![];
    for p in list {
        let id = p.Id().ok()?;
        let display = p.DisplayName().map(|s| s.to_string()).unwrap_or_default();
        out.push((format!("{} {display}", id.Name().ok()?), id.Publisher().map(|s| s.to_string()).unwrap_or_default()));
    }
    Some(out)
}
