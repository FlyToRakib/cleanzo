//! Read-only registry evidence.

use winreg::RegKey;
use winreg::enums::*;

#[derive(Debug, Clone, Default)]
pub struct UninstallEntry {
    pub key: String,
    pub name: String,
    pub publisher: String,
    pub install_location: String,
    pub display_icon: String,
}

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

/// Installed programs from every per-user and per-machine view. The flag is false when any view
/// could not be read completely.
pub fn uninstall_entries() -> (Vec<UninstallEntry>, bool) {
    let mut out = vec![];
    let mut complete = true;
    for (hive, view) in [
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, KEY_WOW64_64KEY),
        (HKEY_CURRENT_USER, KEY_WOW64_32KEY),
    ] {
        let root = match RegKey::predef(hive).open_subkey_with_flags(UNINSTALL, KEY_READ | view) {
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                complete = false;
                continue;
            }
        };
        for name in root.enum_keys() {
            let Ok(name) = name else {
                complete = false;
                break;
            };
            let Ok(k) = root.open_subkey_with_flags(&name, KEY_READ | view) else {
                complete = false;
                continue;
            };
            let get = |v: &str| k.get_value::<String, _>(v).unwrap_or_default().trim_matches(['"', ' ', '\0']).to_owned();
            out.push(UninstallEntry {
                name: get("DisplayName"),
                publisher: get("Publisher"),
                install_location: get("InstallLocation"),
                display_icon: get("DisplayIcon"),
                key: name,
            });
        }
    }
    (out, complete)
}

/// True when Windows has servicing work waiting for a restart. Its files may still be in Temp.
pub fn reboot_pending() -> bool {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired",
    ]
    .iter()
    .any(|k| hklm.open_subkey_with_flags(k, KEY_READ | KEY_WOW64_64KEY).is_ok())
}
