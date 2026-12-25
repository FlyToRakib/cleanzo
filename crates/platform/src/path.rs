//! Path conversion and strict syntactic validation.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf, Prefix};

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

/// NUL-terminated `\\?\C:\...` form, which disables Win32 path rewriting and MAX_PATH.
pub fn verbatim(path: &Path) -> Vec<u16> {
    let mut raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
    if !raw.starts_with(&prefix) {
        // The verbatim form takes names literally, so `/` would no longer separate folders.
        raw.iter_mut().filter(|c| **c == u16::from(b'/')).for_each(|c| *c = u16::from(b'\\'));
        raw.splice(0..0, prefix);
    }
    raw.push(0);
    raw
}

/// Strip `\\?\` from a drive-letter path.
pub fn simplify(path: &Path) -> PathBuf {
    let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
    match raw.strip_prefix(prefix.as_slice()) {
        Some(rest) if rest.get(1) == Some(&(b':' as u16)) => OsString::from_wide(rest).into(),
        _ => path.to_path_buf(),
    }
}

/// Accept only an unambiguous local path such as `C:\a\b`.
///
/// Rejects UNC, device and relative paths, `.` and `..`, alternate data streams, reserved names,
/// trailing dots or spaces, control characters and names that are not valid Unicode.
pub fn validate(path: &Path) -> Result<(), &'static str> {
    let text = path.to_str().ok_or("name is not valid Unicode")?;
    if text.contains('/') {
        return Err("path is not in canonical form");
    }
    let mut parts = path.components();
    match parts.next() {
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)) => {}
        _ => return Err("not a local drive path"),
    }
    if !matches!(parts.next(), Some(Component::RootDir)) {
        return Err("path is not absolute");
    }
    // `Path::components` silently drops `.` and doubled separators, so inspect the raw text.
    let rest = &text[3..];
    if rest.is_empty() {
        return Ok(());
    }
    rest.split('\\').try_for_each(validate_component)
}

pub fn validate_component(name: &str) -> Result<(), &'static str> {
    if name.is_empty() || name == "." || name == ".." {
        return Err("path is not in canonical form");
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("name ends with a dot or space");
    }
    if name.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c)) {
        return Err("name has a reserved character");
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|n| {
            let mut c = n.chars();
            matches!((c.next(), c.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
        })
    };
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT") {
        return Err("name is a reserved device");
    }
    Ok(())
}

/// Case-insensitive comparison key.
pub fn key(path: &Path) -> String {
    let s = path.to_string_lossy().to_lowercase();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.trim_end_matches('\\').to_owned()
}

/// True when `path` equals `root` or lies below it, compared by whole components.
pub fn is_within(path: &Path, root: &Path) -> bool {
    let (p, r) = (key(path), key(root));
    p.strip_prefix(&r).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

/// True when `path` is strictly below `root`.
pub fn is_below(path: &Path, root: &Path) -> bool {
    is_within(path, root) && key(path) != key(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ambiguous_paths() {
        for bad in [
            r"\\server\share\x",
            r"\\?\C:\x",
            r"\\.\C:",
            r"C:x",
            r"x\y",
            r"C:\a\..\b",
            r"C:\a\.\b",
            r"C:\a\\b",
            r"C:\a\f.txt:stream",
            r"C:\a\nul",
            r"C:\a\COM1.txt",
            r"C:\a\x.",
            r"C:\a\x ",
            "C:/a/b",
            r"C:\a\",
            "C:\\a\tb",
        ] {
            assert!(validate(Path::new(bad)).is_err(), "{bad:?} must be rejected");
        }
        for ok in [r"C:\", r"C:\a\b.txt", r"D:\Ünï\日本", r"C:\com\console.log", r"C:\a\.hidden"] {
            assert!(validate(Path::new(ok)).is_ok(), "{ok:?} must be accepted");
        }
    }

    #[test]
    fn forward_slashes_open_the_same_folder() {
        let dir = std::env::temp_dir().to_string_lossy().replace('\\', "/");
        assert!(crate::fs::info(Path::new(&dir)).unwrap().is_dir());
    }

    #[test]
    fn containment_is_by_component() {
        assert!(is_within(Path::new(r"C:\Temp\a"), Path::new(r"c:\temp")));
        assert!(!is_within(Path::new(r"C:\Temporary\a"), Path::new(r"C:\Temp")));
        assert!(is_within(Path::new(r"C:\x"), Path::new(r"C:\")));
        assert!(!is_below(Path::new(r"C:\Temp"), Path::new(r"C:\Temp")));
    }
}
