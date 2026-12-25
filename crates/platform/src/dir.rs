//! Fast directory listing. One call returns names, sizes, times and file IDs in bulk, so files
//! are never opened one by one.

use crate::{WinResult, fs, io_err};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::*;

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: OsString,
    pub size: u64,
    pub allocated: u64,
    pub created: i64,
    pub modified: i64,
    pub attributes: u32,
    /// Zero when the filesystem does not provide one.
    pub file_id: u128,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.attributes & fs::ATTR_DIRECTORY != 0
    }
    pub fn is_reparse(&self) -> bool {
        self.attributes & fs::ATTR_REPARSE != 0
    }
    pub fn is_cloud(&self) -> bool {
        self.attributes & fs::ATTR_CLOUD != 0
    }
}

const BUF_WORDS: usize = 16 * 1024; // 128 KiB

/// List one directory. Refuses to list through a link.
pub fn read(path: &Path) -> WinResult<Vec<Entry>> {
    let handle = fs::open_dir(path)?;
    if fs_attributes(&handle)? & fs::ATTR_REPARSE != 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "folder is a link"));
    }
    let raw = HANDLE(handle.as_raw_handle());
    let mut buf = vec![0u64; BUF_WORDS];
    let mut out = Vec::new();
    let mut extended = true;
    loop {
        let class = if extended { FileIdExtdDirectoryInfo } else { FileFullDirectoryInfo };
        // SAFETY: the buffer is writable for the size passed and aligned to 8 bytes.
        let r = unsafe { GetFileInformationByHandleEx(raw, class, buf.as_mut_ptr().cast(), (BUF_WORDS * 8) as u32) };
        match r {
            Ok(()) if extended => parse::<FILE_ID_EXTD_DIR_INFO>(&buf, &mut out),
            Ok(()) => parse::<FILE_FULL_DIR_INFO>(&buf, &mut out),
            Err(e) if e.code() == ERROR_NO_MORE_FILES.to_hresult() || e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {
                return Ok(out);
            }
            // FAT and exFAT do not offer the extended listing.
            Err(_) if extended && out.is_empty() => extended = false,
            Err(e) => return Err(io_err(e)),
        }
    }
}

fn fs_attributes(handle: &impl AsRawHandle) -> WinResult<u32> {
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: struct and size match the class.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(handle.as_raw_handle()),
            FileBasicInfo,
            (&raw mut basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .map_err(io_err)?;
    Ok(basic.FileAttributes)
}

trait Record {
    /// # Safety
    /// `rec` must point at a complete record written by Windows.
    unsafe fn read(rec: *const Self) -> (u32, Entry);
}

unsafe fn name_of(ptr: *const u16, bytes: u32) -> OsString {
    // SAFETY: the caller passes the name pointer and byte length from one Windows record.
    OsString::from_wide(unsafe { std::slice::from_raw_parts(ptr, bytes as usize / 2) })
}

impl Record for FILE_ID_EXTD_DIR_INFO {
    unsafe fn read(rec: *const Self) -> (u32, Entry) {
        // SAFETY: guaranteed by the trait contract.
        unsafe {
            let r = &*rec;
            (
                r.NextEntryOffset,
                Entry {
                    name: name_of((&raw const (*rec).FileName).cast(), r.FileNameLength),
                    size: r.EndOfFile as u64,
                    allocated: r.AllocationSize as u64,
                    created: r.CreationTime,
                    modified: r.LastWriteTime,
                    attributes: r.FileAttributes,
                    file_id: u128::from_le_bytes(r.FileId.Identifier),
                },
            )
        }
    }
}

impl Record for FILE_FULL_DIR_INFO {
    unsafe fn read(rec: *const Self) -> (u32, Entry) {
        // SAFETY: guaranteed by the trait contract.
        unsafe {
            let r = &*rec;
            (
                r.NextEntryOffset,
                Entry {
                    name: name_of((&raw const (*rec).FileName).cast(), r.FileNameLength),
                    size: r.EndOfFile as u64,
                    allocated: r.AllocationSize as u64,
                    created: r.CreationTime,
                    modified: r.LastWriteTime,
                    attributes: r.FileAttributes,
                    file_id: 0,
                },
            )
        }
    }
}

fn parse<T: Record>(buf: &[u64], out: &mut Vec<Entry>) {
    let mut offset = 0usize;
    loop {
        // SAFETY: Windows wrote a chain of records whose offsets stay inside the buffer.
        let (next, entry) = unsafe { T::read(buf.as_ptr().cast::<u8>().add(offset).cast()) };
        if entry.name != "." && entry.name != ".." {
            out.push(entry);
        }
        if next == 0 {
            return;
        }
        offset += next as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_matches_handle_metadata() {
        let t = tempfile::tempdir().unwrap();
        for i in 0..1500 {
            std::fs::write(t.path().join(format!("file-{i:04}-日本.bin")), vec![0u8; i]).unwrap();
        }
        std::fs::create_dir(t.path().join("sub")).unwrap();
        let list = read(t.path()).unwrap();
        assert_eq!(list.len(), 1501);
        assert_eq!(list.iter().map(|e| e.size).filter(|s| *s < 1500).sum::<u64>(), (0..1500u64).sum());
        let e = list.iter().find(|e| e.name == "file-0042-日本.bin").unwrap();
        let i = fs::info(&t.path().join(&e.name)).unwrap();
        assert_eq!((i.size, i.modified, i.file_id), (42, e.modified, e.file_id));
    }

    #[test]
    fn empty_folder_is_empty() {
        assert!(read(tempfile::tempdir().unwrap().path()).unwrap().is_empty());
    }
}
