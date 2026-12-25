//! Pins every ancestor directory of a target so none can be renamed, deleted or replaced by a
//! link between the check and the mutation.
//!
//! Each level is opened without `FILE_SHARE_DELETE` and without following links. A non-empty
//! directory cannot be turned into a reparse point, and each pinned level contains the next, so
//! the whole chain stays fixed while it is held. Consecutive targets in one folder reuse it.

use crate::{WinResult, fs};
use std::ffi::OsString;
use std::io;
use std::os::windows::io::OwnedHandle;
use std::path::{Component, Path, PathBuf};

#[derive(Default)]
pub struct ChainLock {
    root: Option<PathBuf>,
    levels: Vec<(OsString, OwnedHandle)>,
    root_handle: Option<OwnedHandle>,
}

impl ChainLock {
    /// Pin `dir` and all of its parents, reusing the part shared with the previous call.
    pub fn pin(&mut self, dir: &Path) -> WinResult<()> {
        let mut parts = dir.components();
        let (Some(prefix @ Component::Prefix(_)), Some(Component::RootDir)) = (parts.next(), parts.next()) else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not an absolute path"));
        };
        let mut root = PathBuf::from(prefix.as_os_str());
        root.push("\\");
        if self.root.as_ref() != Some(&root) {
            self.release();
            self.root_handle = Some(pin_one(&root)?);
            self.root = Some(root.clone());
        }
        let names: Vec<OsString> = parts.map(|c| c.as_os_str().to_owned()).collect();
        let shared = self.levels.iter().zip(&names).take_while(|((a, _), b)| a == *b).count();
        // Release deepest first so a parent is never free while its child is still pinned.
        while self.levels.len() > shared {
            self.levels.pop();
        }
        let mut at = root;
        at.extend(&names[..shared]);
        for name in &names[shared..] {
            at.push(name);
            self.levels.push((name.clone(), pin_one(&at)?));
        }
        Ok(())
    }

    pub fn release(&mut self) {
        while self.levels.pop().is_some() {}
        self.root_handle = None;
        self.root = None;
    }
}

impl Drop for ChainLock {
    fn drop(&mut self) {
        self.release();
    }
}

fn pin_one(path: &Path) -> WinResult<OwnedHandle> {
    let handle = fs::open_dir_pinned(path)?;
    let info = fs::query(&handle)?;
    if info.is_reparse() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "a parent folder is a link"));
    }
    if !info.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotADirectory, "a parent is not a folder"));
    }
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_parents_cannot_be_swapped() {
        let t = tempfile::tempdir().unwrap();
        let base = fs::canonical_dir(t.path()).unwrap();
        let deep = base.join("a").join("b");
        std::fs::create_dir_all(&deep).unwrap();
        let mut lock = ChainLock::default();
        lock.pin(&deep).unwrap();
        assert!(std::fs::rename(base.join("a"), base.join("z")).is_err());
        assert!(std::fs::rename(&deep, base.join("z")).is_err());
        lock.release();
        std::fs::rename(base.join("a"), base.join("z")).unwrap();
    }

    #[test]
    fn refuses_a_junction_in_the_chain() {
        let t = tempfile::tempdir().unwrap();
        let base = fs::canonical_dir(t.path()).unwrap();
        std::fs::create_dir_all(base.join("real").join("sub")).unwrap();
        let ok =
            std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(base.join("link")).arg(base.join("real")).output().unwrap();
        assert!(ok.status.success());
        assert!(ChainLock::default().pin(&base.join("link").join("sub")).is_err());
        assert!(ChainLock::default().pin(&base.join("real").join("sub")).is_ok());
    }
}
