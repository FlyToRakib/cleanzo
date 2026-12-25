//! Compiled protection policy. It has the last word over rule files, settings and the UI.
//!
//! The policy only answers "may this path be touched for this purpose". It never touches disk
//! contents and never deletes.

use cleanzo_platform::folders::Folders;
use cleanzo_platform::path::{is_below, is_within, key, validate};
use std::path::{Component, Path, PathBuf};

pub const POLICY_VERSION: u32 = 1;

/// Why a mutation is being requested. Each purpose has its own, separate reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Purpose {
    /// Disposable file matched by a bundled rule.
    Cache,
    /// Whole leftover folder of a removed app. Quarantine only.
    Leftover,
    /// A file the user picked by hand. Recycle Bin only.
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denied(pub &'static str);

#[derive(Debug, Clone)]
pub struct Policy {
    folders: Folders,
    /// Cleanzo's own data: journal, quarantine, settings.
    own_data: PathBuf,
    exclusions: Vec<PathBuf>,
    /// When set, nothing outside this folder may ever be mutated. Used by every test.
    confine: Option<PathBuf>,
}

/// Folder names that only ever hold regenerable data. A cache rule must pass through one of
/// these, so a wrong or hostile rule file still cannot reach settings or documents.
const DISPOSABLE_DIRS: &[&str] = &[
    "cache",
    "cache2",
    "code cache",
    "gpucache",
    "shadercache",
    "grshadercache",
    "graphitedawncache",
    "dawncache",
    "dawngraphitecache",
    "dawnwebgpucache",
    "cacheddata",
    "cachedextensionvsixs",
    "d3dscache",
    "dxcache",
    "glcache",
    "dxccache",
    "inetcache",
    "crashdumps",
    "reportarchive",
    "reportqueue",
    "npm-cache",
    "go-build",
    "v3-cache",
    "logs",
    "log",
    "media cache files",
    "media cache",
    "temp",
];

/// Keys, vaults and version control. Out of reach for every purpose, even a manual pick.
const SECRET_NAMES: &[&str] = &[
    "wallet",
    "wallets",
    "keystore",
    "wallet.dat",
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".git",
    ".hg",
    ".svn",
    "key4.db",
    "logins.json",
    "cert9.db",
    "login data",
];

/// Names that hold accounts, history, settings or saved work. Never disposable.
const SENSITIVE_NAMES: &[&str] = &[
    "cookies",
    "cookies-journal",
    "login data",
    "login data for account",
    "web data",
    "local state",
    "preferences",
    "secure preferences",
    "history",
    "bookmarks",
    "favicons",
    "top sites",
    "sessions",
    "session storage",
    "local storage",
    "indexeddb",
    "databases",
    "extensions",
    "local extension settings",
    "sync data",
    "network",
    "places.sqlite",
    "cookies.sqlite",
    "credentials",
    "vault",
    "protect",
    "crypto",
    "keepass",
    "1password",
    "bitwarden",
    "mail",
    "outlook",
    "thunderbird",
    "content.outlook",
    "backup",
    "backups",
    "saves",
    "savegames",
];

/// File types that are keys, vaults, mail stores or databases.
const SENSITIVE_EXTENSIONS: &[&str] = &["kdbx", "pem", "pfx", "p12", "key", "ppk", "pst", "ost", "gpg", "asc", "wallet", "keychain", "jks"];

/// Root-level names that belong to Windows on any volume.
const SYSTEM_ROOT_NAMES: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    "recovery",
    "boot",
    "efi",
    "windows",
    "windows.old",
    "program files",
    "program files (x86)",
    "programdata",
    "windowsapps",
    "$windows.~bt",
    "$windows.~ws",
    "$winreagent",
    "$sysreset",
    "msocache",
    "perflogs",
    "config.msi",
    "documents and settings",
    "bootmgr",
    "pagefile.sys",
    "hiberfil.sys",
    "swapfile.sys",
    "dumpstack.log.tmp",
];

impl Policy {
    pub fn new(folders: Folders, own_data: PathBuf, exclusions: Vec<PathBuf>, confine: Option<PathBuf>) -> Self {
        Self { folders, own_data, exclusions, confine }
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    pub fn own_data(&self) -> &Path {
        &self.own_data
    }

    pub fn with_exclusions(mut self, exclusions: Vec<PathBuf>) -> Self {
        self.exclusions = exclusions;
        self
    }

    pub fn is_excluded(&self, path: &Path) -> bool {
        self.exclusions.iter().any(|e| is_within(path, e))
    }

    /// Rules shared by every purpose, including restoring files.
    fn check_common(&self, path: &Path) -> Result<(), Denied> {
        validate(path).map_err(Denied)?;
        if let Some(c) = &self.confine
            && !is_below(path, c)
        {
            return Err(Denied("outside the test sandbox"));
        }
        if self.is_excluded(path) {
            return Err(Denied("excluded by you"));
        }
        if is_within(path, &self.own_data) || is_within(&self.own_data, path) {
            return Err(Denied("Cleanzo's own data"));
        }
        if let Some(Component::Normal(first)) = path.components().nth(2) {
            let first = first.to_string_lossy().to_lowercase();
            if SYSTEM_ROOT_NAMES.contains(&first.as_str()) {
                return Err(Denied("Windows system area"));
            }
        } else {
            return Err(Denied("a drive root"));
        }
        let f = &self.folders;
        if f.system.iter().any(|s| is_within(path, s) || is_within(s, path)) {
            return Err(Denied("Windows system area"));
        }
        // Containers themselves are never targets.
        let containers = [&f.profile, &f.local, &f.local_low, &f.roaming, &f.profiles_root];
        if containers.iter().any(|c| is_within(c, path)) || f.personal.iter().any(|p| is_within(p, path)) {
            return Err(Denied("a profile folder"));
        }
        if is_within(path, &f.profiles_root) && !is_within(path, &f.profile) {
            return Err(Denied("belongs to another user"));
        }
        Ok(())
    }

    pub fn check(&self, path: &Path, purpose: Purpose) -> Result<(), Denied> {
        self.check_common(path)?;
        let f = &self.folders;
        let in_app_data = [&f.local, &f.local_low, &f.roaming].into_iter().find(|r| is_below(path, r));
        match purpose {
            Purpose::Cache => {
                self.deny_personal(path)?;
                let root = in_app_data.ok_or(Denied("outside the app data folders"))?;
                deny_sensitive(path)?;
                let rel = key(path);
                let rel = &rel[key(root).len() + 1..];
                let mut dirs = rel.split('\\');
                dirs.next_back(); // the file itself does not count
                if dirs.any(|d| DISPOSABLE_DIRS.contains(&d)) || is_explorer_thumbnail(rel) {
                    Ok(())
                } else {
                    Err(Denied("not inside a known cache folder"))
                }
            }
            Purpose::Leftover => {
                self.deny_personal(path)?;
                let root = in_app_data.ok_or(Denied("outside the app data folders"))?;
                deny_sensitive(path)?;
                let depth = key(path)[key(root).len() + 1..].split('\\').count();
                let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                if depth == 1 && is_shared_folder(&name) {
                    return Err(Denied("shared by several apps"));
                }
                if depth > 2 {
                    return Err(Denied("not an app folder"));
                }
                Ok(())
            }
            Purpose::Manual => {
                if is_within(path, &f.profile) && in_profile_app_data(path, &f.profile) {
                    return Err(Denied("app data is managed by its app"));
                }
                deny_names(path, &[SECRET_NAMES])
            }
        }
    }

    /// Restoring must land in a place the entry could have come from.
    pub fn check_restore(&self, path: &Path) -> Result<(), Denied> {
        self.check(path, Purpose::Cache).or_else(|_| self.check(path, Purpose::Leftover))
    }

    fn deny_personal(&self, path: &Path) -> Result<(), Denied> {
        if self.folders.personal.iter().any(|p| is_within(path, p)) {
            return Err(Denied("a personal folder"));
        }
        Ok(())
    }
}

fn in_profile_app_data(path: &Path, profile: &Path) -> bool {
    is_within(path, &profile.join("AppData"))
}

fn is_explorer_thumbnail(rel: &str) -> bool {
    rel.strip_prefix(r"microsoft\windows\explorer\")
        .is_some_and(|n| !n.contains('\\') && n.ends_with(".db") && (n.starts_with("thumbcache_") || n.starts_with("iconcache_")))
}

fn deny_sensitive(path: &Path) -> Result<(), Denied> {
    deny_names(path, &[SECRET_NAMES, SENSITIVE_NAMES])
}

fn deny_names(path: &Path, lists: &[&[&str]]) -> Result<(), Denied> {
    for part in path.components().skip(2) {
        let part = part.as_os_str().to_string_lossy().to_lowercase();
        if lists.iter().any(|l| l.contains(&part.as_str())) {
            return Err(Denied("may hold accounts, keys or saved work"));
        }
    }
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if SENSITIVE_EXTENSIONS.contains(&ext.as_str()) {
        return Err(Denied("may hold accounts, keys or saved work"));
    }
    Ok(())
}

/// True when a name on its own marks sensitive content.
pub fn is_sensitive_name(name: &str) -> bool {
    deny_sensitive(&Path::new(r"C:\x").join(name)).is_err()
}

/// App data folders shared between unrelated programs. Never treated as one app's leftover.
pub fn is_shared_folder(name: &str) -> bool {
    const SHARED: &[&str] = &[
        "microsoft",
        "windows",
        "packages",
        "temp",
        "programs",
        "google",
        "mozilla",
        "adobe",
        "apple",
        "apple computer",
        "nvidia",
        "nvidia corporation",
        "amd",
        "intel",
        "comms",
        "connecteddevicesplatform",
        "publishers",
        "virtualstore",
        "d3dscache",
        "crashdumps",
        "package cache",
        "history",
        "temporary internet files",
        "application data",
        "elevateddiagnostics",
        "diagnostics",
        "peerdistrepub",
        "placeholdertilelogofolder",
        "tileddatalayer",
        "npm",
        "npm-cache",
        "pip",
        "python",
        "java",
        "oracle",
        "sun",
        "jetbrains",
        "nuget",
        "assembly",
        "isolatedstorage",
        "gtk-3.0",
        "fontconfig",
        "cache",
        "common",
        "identities",
        "macromedia",
        "installshield installation information",
        "cleanzo",
        "com.flytorakib.cleanzo",
        "onedrive",
        "steam",
    ];
    SHARED.contains(&name.to_lowercase().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn policy() -> Policy {
        let p = |s: &str| PathBuf::from(s);
        let folders = Folders {
            profile: p(r"C:\Users\me"),
            local: p(r"C:\Users\me\AppData\Local"),
            local_low: p(r"C:\Users\me\AppData\LocalLow"),
            roaming: p(r"C:\Users\me\AppData\Roaming"),
            personal: vec![p(r"C:\Users\me\Documents"), p(r"D:\Photos")],
            system: vec![p(r"C:\Windows"), p(r"C:\Program Files"), p(r"C:\ProgramData")],
            profiles_root: p(r"C:\Users"),
            start_menus: vec![],
        };
        Policy::new(folders, p(r"C:\Users\me\AppData\Local\Cleanzo"), vec![p(r"C:\Users\me\AppData\Local\Temp\keep")], None)
    }

    fn all_denied(path: &str) {
        for purpose in [Purpose::Cache, Purpose::Leftover, Purpose::Manual] {
            assert!(policy().check(Path::new(path), purpose).is_err(), "{path} allowed for {purpose:?}");
        }
    }

    #[test]
    fn system_and_container_paths_are_always_denied() {
        for p in [
            r"C:\",
            r"C:\Windows\Temp\x.tmp",
            r"C:\Program Files\App\Cache\x",
            r"C:\ProgramData\App\Cache\x",
            r"C:\pagefile.sys",
            r"D:\$RECYCLE.BIN\x",
            r"D:\System Volume Information\x",
            r"C:\Users",
            r"C:\Users\me",
            r"C:\Users\me\AppData",
            r"C:\Users\me\AppData\Local",
            r"C:\Users\other\AppData\Local\Temp\x.tmp",
            r"C:\Users\me\Documents",
            r"C:\Users\me\AppData\Local\Cleanzo\data.db",
            r"C:\Users\me\AppData\Local\Temp\keep\x.tmp",
            r"C:\Users\me\.ssh\id_rsa",
            r"C:\Users\me\repo\.git\objects\a",
            r"D:\vault.kdbx",
            r"C:\Users\me\AppData\Local\Temp\..\..\..\Documents\x",
            r"\\server\share\Temp\x",
        ] {
            all_denied(p);
        }
    }

    #[test]
    fn cache_purpose_needs_a_known_cache_folder() {
        let p = policy();
        let ok = |s: &str| p.check(Path::new(s), Purpose::Cache).is_ok();
        assert!(ok(r"C:\Users\me\AppData\Local\Temp\a\b.tmp"));
        assert!(ok(r"C:\Users\me\AppData\Local\Google\Chrome\User Data\Default\Cache\Cache_Data\f_1"));
        assert!(ok(r"C:\Users\me\AppData\Local\Microsoft\Windows\Explorer\thumbcache_96.db"));
        assert!(!ok(r"C:\Users\me\AppData\Local\Google\Chrome\User Data\Default\Login Data"));
        assert!(!ok(r"C:\Users\me\AppData\Local\Google\Chrome\User Data\Default\Network\Cache\x"));
        assert!(!ok(r"C:\Users\me\AppData\Roaming\App\settings.json"));
        assert!(!ok(r"C:\Users\me\AppData\Roaming\App\cache"), "a file named cache is not a cache folder");
        assert!(!ok(r"C:\Users\me\AppData\Local\Microsoft\Windows\Explorer\other.db"));
        assert!(!ok(r"D:\Temp\x.tmp"));
        assert!(!ok(r"C:\Users\me\Documents\Cache\x"));
    }

    #[test]
    fn leftovers_reach_only_app_folders() {
        let p = policy();
        let ok = |s: &str| p.check(Path::new(s), Purpose::Leftover).is_ok();
        assert!(ok(r"C:\Users\me\AppData\Roaming\OldApp"));
        assert!(ok(r"C:\Users\me\AppData\Local\Vendor\OldApp"));
        assert!(!ok(r"C:\Users\me\AppData\Roaming\Microsoft"));
        assert!(!ok(r"C:\Users\me\AppData\Local\a\b\c"));
        assert!(!ok(r"C:\Users\me\OldApp"));
        assert!(!ok(r"C:\Users\me\AppData\Roaming\Thunderbird"));
    }

    #[test]
    fn manual_reaches_personal_files_but_not_app_data() {
        let p = policy();
        let ok = |s: &str| p.check(Path::new(s), Purpose::Manual).is_ok();
        assert!(ok(r"C:\Users\me\Documents\big.iso"));
        assert!(ok(r"D:\Photos\a.jpg"));
        assert!(ok(r"D:\Backup\old.zip"), "a hand-picked backup is the user's call");
        assert!(!ok(r"C:\Users\me\AppData\Local\Temp\x.tmp"));
    }

    #[test]
    fn confinement_beats_everything() {
        let mut p = policy();
        p.confine = Some(PathBuf::from(r"C:\Users\me\AppData\Local\Temp\box"));
        assert!(p.check(Path::new(r"C:\Users\me\AppData\Local\Temp\x.tmp"), Purpose::Cache).is_err());
        assert!(p.check(Path::new(r"C:\Users\me\AppData\Local\Temp\box\x.tmp"), Purpose::Cache).is_ok());
        assert!(p.check(Path::new(r"C:\Users\me\Documents\big.iso"), Purpose::Manual).is_err());
    }

    proptest! {
        /// Whatever text arrives, an allowed cache target is below app data and not protected.
        #[test]
        fn allowed_cache_paths_stay_in_app_data(s in r"(C:\\Users\\me\\AppData\\(Local|Roaming)\\)?[a-zA-Z.\\ :/]{0,40}(Temp|Cache|Cookies)?\\?[a-z.]{0,8}") {
            if policy().check(Path::new(&s), Purpose::Cache).is_ok() {
                let k = s.to_lowercase();
                prop_assert!(k.starts_with(r"c:\users\me\appdata\"));
                prop_assert!(!k.contains(r"\..") && !k.contains("cookies\\") && !k.contains('/'));
            }
        }
    }
}
